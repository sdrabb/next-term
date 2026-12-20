//! Highlighting for Zim wiki pages (the `.txt` files of a Zim notebook):
//! the header (`Content-Type: text/x-zim-wiki` …), headings (`====== Page
//! ======` down to `== Small ==`), verbatim blocks and ''inline'' verbatim
//! between `'''` lines, **bold**, //italic//, [[links]], web addresses,
//! bullets and checkboxes, and @tags.

use std::ops::Range;
use std::sync::OnceLock;

use regex::Regex;

use crate::highlight::{HighlightKind, HighlightSpan};

/// The first line of every Zim page.
pub(crate) const CONTENT_TYPE: &str = "Content-Type: text/x-zim-wiki";

struct Patterns {
    heading: Regex,
    bullet: Regex,
    inline: Regex,
}

fn patterns() -> &'static Patterns {
    static PATTERNS: OnceLock<Patterns> = OnceLock::new();
    PATTERNS.get_or_init(|| {
        let regex = |pattern: &str| Regex::new(pattern).expect("valid zim pattern");
        Patterns {
            heading: regex(r"^(={2,6})\s.*\s(={2,6})\s*$"),
            bullet: regex(r"^\s*(?:\*|\d+\.|[a-zA-Z]\.|\[[ *x<>]\])\s"),
            inline: regex(
                r#"(?P<verbatim>''[^']+?'')|(?P<bold>\*\*[^*]+?\*\*)|(?P<italic>//[^/]+?//)|(?P<link>\[\[[^\]]+\]\])|(?P<url>\b(?:https?|ftp|file)://[^\s"'<>\]]+)|(?P<tag>(?:^|\s)@\w+)"#,
            ),
        }
    })
}

/// Highlights a Zim page.
pub fn highlight(source: &str) -> Vec<HighlightSpan> {
    let patterns = patterns();
    let mut spans = Vec::new();
    let mut push = |range: Range<usize>, kind: HighlightKind| {
        if !range.is_empty() {
            spans.push(HighlightSpan { range, kind });
        }
    };
    let mut in_header = source.starts_with(CONTENT_TYPE);
    let mut verbatim = false;
    let mut after_title = false;
    let mut start = 0;
    for line in source.split_inclusive('\n') {
        let text = line.trim_end_matches(['\n', '\r']);
        let range = start..start + text.len();
        start += line.len();
        if in_header {
            if text.is_empty() {
                in_header = false;
            } else {
                push(range, HighlightKind::Comment);
            }
            continue;
        }
        if text.trim() == "'''" {
            push(range, HighlightKind::Punctuation);
            verbatim = !verbatim;
            continue;
        }
        if verbatim {
            push(range, HighlightKind::String);
            continue;
        }
        // "Created Thursday 18 December 2026" under the page's title.
        if after_title && text.starts_with("Created ") {
            push(range, HighlightKind::Comment);
            after_title = false;
            continue;
        }
        after_title = false;
        if let Some(captures) = patterns.heading.captures(text) {
            after_title = captures[1].len() == 6;
            push(range, HighlightKind::Heading);
            continue;
        }
        let mut from = 0;
        if let Some(bullet) = patterns.bullet.find(text) {
            push(range.start..range.start + bullet.end(), HighlightKind::Punctuation);
            from = bullet.end();
        }
        for captures in patterns.inline.captures_iter(&text[from..]) {
            let Some((name, found)) = ["verbatim", "bold", "italic", "link", "url", "tag"]
                .into_iter()
                .find_map(|name| captures.name(name).map(|found| (name, found)))
            else {
                continue;
            };
            let kind = match name {
                "verbatim" => HighlightKind::String,
                "bold" => HighlightKind::Keyword,
                "italic" => HighlightKind::Type,
                "link" | "url" => HighlightKind::Link,
                _ => HighlightKind::Label,
            };
            let shift = range.start + from;
            let skip = if name == "tag" { found.as_str().len() - found.as_str().trim_start().len() } else { 0 };
            push(shift + found.start() + skip..shift + found.end(), kind);
        }
    }
    spans
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(source: &str) -> Vec<(&str, HighlightKind)> {
        highlight(source).into_iter().map(|span| (&source[span.range], span.kind)).collect()
    }

    #[test]
    fn a_page() {
        let page = "Content-Type: text/x-zim-wiki\nWiki-Format: zim 0.6\n\n====== Rust ======\nCreated Thursday 18 December 2026\n\n==== 14:02 · main.rs:3 ====\n'''\nfn main() {}\n'''\n* see [[Other:Page]] and **this** @todo\n";
        assert_eq!(
            kinds(page),
            [
                ("Content-Type: text/x-zim-wiki", HighlightKind::Comment),
                ("Wiki-Format: zim 0.6", HighlightKind::Comment),
                ("====== Rust ======", HighlightKind::Heading),
                ("Created Thursday 18 December 2026", HighlightKind::Comment),
                ("==== 14:02 · main.rs:3 ====", HighlightKind::Heading),
                ("'''", HighlightKind::Punctuation),
                ("fn main() {}", HighlightKind::String),
                ("'''", HighlightKind::Punctuation),
                ("* ", HighlightKind::Punctuation),
                ("[[Other:Page]]", HighlightKind::Link),
                ("**this**", HighlightKind::Keyword),
                ("@todo", HighlightKind::Label),
            ]
        );
    }
}
