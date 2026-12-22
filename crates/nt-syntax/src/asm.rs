//! Assembly as the GNU assembler reads it (`.s`, `.S`: Linux, U-Boot,
//! firmware), for any processor.
//!
//! Each processor has its own instructions, registers and even comment
//! signs, and `.S` files have C preprocessor lines and macros. So a line is
//! read by where things are, not by what they're called: a label ends with
//! `:`, a directive starts with `.`, and what comes first is an instruction.

use crate::highlight::{HighlightKind, HighlightSpan};

pub(crate) fn highlight(source: &str) -> Vec<HighlightSpan> {
    let mut spans = Vec::new();
    let mut start = 0;
    let mut in_comment = false;
    for line in source.split_inclusive('\n') {
        in_comment = highlight_line(line.trim_end(), start, in_comment, &mut spans);
        start += line.len();
    }
    spans
}

/// Highlights a line that starts at `start`; `in_comment`: inside `/* */`.
/// Returns whether the next one is.
fn highlight_line(line: &str, start: usize, mut in_comment: bool, spans: &mut Vec<HighlightSpan>) -> bool {
    let bytes = line.as_bytes();
    let mut push = |from: usize, to: usize, kind| spans.push(HighlightSpan { range: start + from..start + to, kind });
    let is_word = |byte: u8| byte.is_ascii_alphanumeric() || b"_.$\\".contains(&byte) || byte >= 0x80;
    let mut at = 0;
    // Only spaces and labels so far: an instruction comes next.
    let mut first = true;
    // After `#include`: `<file>` is a string.
    let mut include = false;
    while at < bytes.len() {
        let rest = &line[at..];
        if in_comment || rest.starts_with("/*") {
            let skip = if in_comment { 0 } else { 2 };
            let end = rest[skip..].find("*/").map(|end| at + skip + end + 2);
            in_comment = end.is_none();
            let to = end.unwrap_or(line.len());
            push(at, to, HighlightKind::Comment);
            at = to;
            continue;
        }
        let byte = bytes[at];
        let then_space = bytes.get(at + 1).is_none_or(|next| next.is_ascii_whitespace());
        // `#`: a preprocessor line, a comment, or ARM's `#1`. `@`: ARM's
        // comment, or `@function`. `;`: a comment, or between instructions.
        if byte == b'#' && first {
            let word = rest[1..].trim_start().split(|c: char| !c.is_ascii_alphabetic()).next().unwrap_or_default();
            const PREPROCESSOR: &[&str] =
                &["include", "define", "undef", "if", "ifdef", "ifndef", "elif", "else", "endif", "error", "warning", "pragma"];
            if PREPROCESSOR.contains(&word) {
                let to = at + rest.find(word).unwrap_or(0) + word.len();
                push(at, to, HighlightKind::Keyword);
                include = word == "include";
                first = false;
                at = to;
                continue;
            }
        }
        let comment = rest.starts_with("//") || (byte == b'#' || byte == b'@') && (first || then_space) || byte == b';' && first;
        if comment {
            push(at, line.len(), HighlightKind::Comment);
            return false;
        }
        match byte {
            b'"' | b'<' if byte == b'"' || include => {
                let close = if byte == b'<' { b'>' } else { b'"' };
                let mut to = at + 1;
                while to < bytes.len() && bytes[to] != close {
                    to += if bytes[to] == b'\\' { 2 } else { 1 };
                }
                // (A `\` may have skipped into a wide character.)
                let mut to = (to + 1).min(line.len());
                while !line.is_char_boundary(to) {
                    to += 1;
                }
                push(at, to, HighlightKind::String);
                at = to;
                first = false;
            }
            b'%' if bytes.get(at + 1).is_some_and(u8::is_ascii_alphabetic) => {
                // x86's %rax (and `%function`).
                let to = at + 1 + word_length(&bytes[at + 1..], is_word);
                push(at, to, HighlightKind::BuiltinVariable);
                at = to;
                first = false;
            }
            _ if is_word(byte) => {
                let to = at + word_length(&bytes[at..], is_word);
                let word = &line[at..to];
                let label = first && bytes.get(to) == Some(&b':');
                let digits = word.trim_start_matches('$');
                let kind = if label {
                    Some(HighlightKind::Label)
                } else if first && word.starts_with('.') {
                    Some(HighlightKind::Keyword)
                } else if first {
                    Some(HighlightKind::Function)
                } else if digits.starts_with(|c: char| c.is_ascii_digit()) {
                    Some(HighlightKind::Number)
                } else if is_register(word) {
                    Some(HighlightKind::BuiltinVariable)
                } else {
                    None
                };
                if let Some(kind) = kind {
                    push(at, to, kind);
                }
                first = label;
                at = if label { to + 1 } else { to };
            }
            // The next instruction of the line.
            b';' => {
                first = true;
                at += 1;
            }
            _ => {
                first &= byte.is_ascii_whitespace();
                at += 1;
            }
        }
    }
    in_comment
}

fn word_length(bytes: &[u8], is_word: impl Fn(u8) -> bool) -> usize {
    bytes.iter().position(|byte| !is_word(*byte)).unwrap_or(bytes.len())
}

/// `r0`, `x30`, `w1`, `v2.4s`, `sp`, `a0` (RISC-V)...
fn is_register(word: &str) -> bool {
    let word = word.split('.').next().unwrap_or(word).to_ascii_lowercase();
    if matches!(word.as_str(), "sp" | "lr" | "pc" | "fp" | "ip" | "ra" | "gp" | "tp" | "zero" | "xzr" | "wzr" | "cpsr" | "spsr") {
        return true;
    }
    let number = word.trim_start_matches(|c: char| c.is_ascii_lowercase());
    let letters = &word[..word.len() - number.len()];
    matches!(letters, "r" | "x" | "w" | "v" | "q" | "d" | "s" | "a" | "t" | "f" | "c" | "p" | "ft" | "fa" | "fs")
        && (1..=2).contains(&number.len())
        && number.chars().all(|c| c.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_of_several_processors() {
        use HighlightKind::*;
        let source = "/* Start\n * here */\n#include <asm/x.h>\n# old style\nstart:\tmov\tr0, #42\t@ one\n\t.word 0x10\n1:\tldr x1, [sp]; ret // two\n\tmovl $5, %eax # three\n\t.type start, @function\n\t.ascii \"a\\\"; \\é\"\n";
        let spans = highlight(source);
        for (needle, kind) in [
            ("/* Start", Some(Comment)),
            (" * here", Some(Comment)),
            ("#include", Some(Keyword)),
            ("<asm", Some(String)),
            ("# old", Some(Comment)),
            ("start:", Some(Label)),
            ("mov\t", Some(Function)),
            ("r0", Some(BuiltinVariable)),
            ("42", Some(Number)),
            ("@ one", Some(Comment)),
            (".word", Some(Keyword)),
            ("0x10", Some(Number)),
            ("1:", Some(Label)),
            ("ldr", Some(Function)),
            ("sp]", Some(BuiltinVariable)),
            ("ret", Some(Function)),
            ("// two", Some(Comment)),
            ("$5", Some(Number)),
            ("%eax", Some(BuiltinVariable)),
            ("# three", Some(Comment)),
            ("@function", None),
            ("\"a", Some(String)),
            ("; \\é", Some(String)),
        ] {
            let at = source.find(needle).unwrap();
            let found = spans.iter().find(|span| span.range.contains(&at)).map(|span| span.kind);
            assert_eq!(found, kind, "{needle:?}");
        }
        assert!(spans.iter().all(|span| source.get(span.range.clone()).is_some()));
        assert!(highlight("\"é\\é\n/*").len() == 2);
    }
}
