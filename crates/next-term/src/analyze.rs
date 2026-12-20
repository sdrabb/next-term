//! Analyze mode: reading a file through `grep`.
//!
//! An editor can switch to Analyze mode (`SPC t a`, Ctrl+Shift+A, or a
//! click on the mode badge). The file is then read-only, and each `grep`
//! typed narrows the lines shown, like a shell pipeline:
//! `grep -i error file | grep -v timeout | grep -C 2 disk`.
//!
//! The real `grep` command does the work, so all its options apply (`-i`,
//! `-v`, `-E`, `-w`, `-C 3`, ...). Each stage is fed the lines the previous
//! one kept, and `-n` is always added so every line shown keeps its line
//! number in the file. `--color=always` marks what matched; this module
//! strips the colour codes and keeps their positions for highlighting.
//!
//! This is plain logic, without UI (`editor_view.rs` draws it), so it's
//! unit-tested here.

use std::io::Write as _;
use std::ops::Range;
use std::process::{Command, Stdio};

use nt_syntax::{HighlightKind, LineSpan};

use crate::editor_line::TAB_WIDTH;

/// One line shown in Analyze mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// The line's index in the file (0-based); `None` for a line that
    /// isn't one of the file's (grep's `--` between context groups, or
    /// output of options like `-c`).
    pub line: Option<usize>,
    pub text: String,
    /// Byte ranges of `text` that matched, to highlight.
    pub matches: Vec<Range<usize>>,
    /// A context line (from `-A`, `-B`, `-C`), not a match.
    pub context: bool,
}

impl Row {
    /// A plain line of the file.
    pub fn plain(line: usize, text: String) -> Self {
        Self {
            line: Some(line),
            text,
            matches: Vec::new(),
            context: false,
        }
    }
}

/// The file's lines, as the rows shown before any grep.
pub fn file_rows(text: &str) -> Vec<Row> {
    let mut rows: Vec<Row> = text
        .split('\n')
        .enumerate()
        .map(|(line, text)| Row::plain(line, text.strip_suffix('\r').unwrap_or(text).into()))
        .collect();
    // A final newline doesn't start another line.
    if text.ends_with('\n') {
        rows.pop();
    }
    rows
}

/// Runs `grep <args>` over the file lines in `input` (rows that aren't
/// file lines are left out, as a pipe would get only text). Returns the
/// rows grep printed, or grep's error message.
pub fn run_grep(args: &str, input: &[Row]) -> Result<Vec<Row>, String> {
    let words = split_args(args)?;
    if words.is_empty() {
        return Err("Type what to grep for, e.g. -i error".into());
    }
    let sources: Vec<&Row> = input.iter().filter(|row| row.line.is_some()).collect();
    let mut stdin_text = String::new();
    for row in &sources {
        stdin_text.push_str(&row.text);
        stdin_text.push('\n');
    }

    let mut child = Command::new("grep")
        .args(["--color=always", "-n"])
        .args(&words)
        // Colour only the matches (GNU grep), not numbers or separators.
        .env("GREP_COLORS", "ms=01;31:mc=01;31:sl=:cx=:fn=:ln=:bn=:se=")
        .env("GREP_COLOR", "01;31")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("Could not run grep: {error}"))?;
    // Write on another thread: grep may fill its output pipe before it has
    // read all of its input.
    let mut stdin = child.stdin.take().expect("stdin is piped");
    let writer = std::thread::spawn(move || {
        // A failed write means grep stopped reading (e.g. `-m 1`): fine.
        let _ = stdin.write_all(stdin_text.as_bytes());
    });
    let output = child
        .wait_with_output()
        .map_err(|error| format!("grep failed: {error}"))?;
    let _ = writer.join();

    // Exit status 1 means "no lines matched", which isn't an error.
    if !output.status.success() && output.status.code() != Some(1) {
        let message = String::from_utf8_lossy(&output.stderr);
        let message = message.lines().next().unwrap_or("").trim();
        return Err(if message.is_empty() {
            format!("grep failed ({})", output.status)
        } else {
            message.to_string()
        });
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    Ok(parse_output(&stdout, |n| sources.get(n).and_then(|row| row.line)))
}

/// Parses grep's `-n --color=always` output. `file_line(n)` gives the file
/// line of grep's input line `n` (0-based).
fn parse_output(output: &str, file_line: impl Fn(usize) -> Option<usize>) -> Vec<Row> {
    output
        .lines()
        .map(|raw| {
            let (text, matches) = strip_colors(raw);
            // "12:text" is a match, "12-text" a context line.
            let digits = text.bytes().take_while(u8::is_ascii_digit).count();
            let separator = text.as_bytes().get(digits).copied();
            let number = (digits > 0)
                .then(|| text[..digits].parse::<usize>().ok())
                .flatten();
            match (number, separator) {
                (Some(number), Some(separator @ (b':' | b'-'))) if number > 0 => {
                    let skip = digits + 1;
                    Row {
                        line: file_line(number - 1),
                        text: text[skip..].to_string(),
                        matches: matches
                            .into_iter()
                            .filter(|range| range.end > skip)
                            .map(|range| range.start.max(skip) - skip..range.end - skip)
                            .collect(),
                        context: separator == b'-',
                    }
                }
                // "--" between context groups, or output such as `-c`'s.
                _ => Row {
                    line: None,
                    text,
                    matches,
                    context: true,
                },
            }
        })
        .collect()
}

/// Removes terminal colour codes (`ESC [ ... m`, `ESC [ K`) from `raw`.
/// Returns the text and the byte ranges that were coloured.
fn strip_colors(raw: &str) -> (String, Vec<Range<usize>>) {
    let mut text = String::with_capacity(raw.len());
    let mut matches = Vec::new();
    let mut start: Option<usize> = None;
    let mut rest = raw;
    while let Some(escape) = rest.find('\x1b') {
        text.push_str(&rest[..escape]);
        rest = &rest[escape + 1..];
        let Some(body) = rest.strip_prefix('[') else {
            continue;
        };
        // The parameters, then the command letter.
        let Some(end) = body.find(|c: char| c.is_ascii_alphabetic()) else {
            rest = body;
            continue;
        };
        let (params, command) = (&body[..end], body.as_bytes()[end]);
        rest = &body[end + 1..];
        if command != b'm' {
            continue;
        }
        if params.is_empty() || params == "0" {
            if let Some(from) = start.take()
                && text.len() > from
            {
                matches.push(from..text.len());
            }
        } else if start.is_none() {
            start = Some(text.len());
        }
    }
    text.push_str(rest);
    if let Some(from) = start
        && text.len() > from
    {
        matches.push(from..text.len());
    }
    (text, matches)
}

/// Splits what was typed into grep's arguments, like a shell would:
/// spaces separate them, quotes (`'...'`, `"..."`) keep spaces in one, and
/// a backslash escapes the next character (outside single quotes).
pub fn split_args(text: &str) -> Result<Vec<String>, String> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            c if c.is_whitespace() => {
                if let Some(word) = word.take() {
                    words.push(word);
                }
            }
            '\'' => {
                let word = word.get_or_insert_with(String::new);
                loop {
                    match chars.next() {
                        Some('\'') => break,
                        Some(c) => word.push(c),
                        None => return Err("Missing closing '".into()),
                    }
                }
            }
            '"' => {
                let word = word.get_or_insert_with(String::new);
                loop {
                    match chars.next() {
                        Some('"') => break,
                        Some('\\') => match chars.next() {
                            Some(c @ ('"' | '\\')) => word.push(c),
                            Some(c) => {
                                word.push('\\');
                                word.push(c);
                            }
                            None => return Err("Missing closing \"".into()),
                        },
                        Some(c) => word.push(c),
                        None => return Err("Missing closing \"".into()),
                    }
                }
            }
            '\\' => {
                let word = word.get_or_insert_with(String::new);
                if let Some(c) = chars.next() {
                    word.push(c);
                }
            }
            c => word.get_or_insert_with(String::new).push(c),
        }
    }
    words.extend(word);
    Ok(words)
}

/// How many columns `text` takes on screen, tabs expanded as
/// [`display_text`] does.
pub fn display_width(text: &str) -> usize {
    text.chars().fold(0, |column, c| if c == '\t' { column + TAB_WIDTH - column % TAB_WIDTH } else { column + 1 })
}

/// Expands tabs to spaces for display, moving the byte ranges in
/// `matches` along with the text.
pub fn display_text(text: &str, matches: &[Range<usize>]) -> (String, Vec<Range<usize>>) {
    if !text.contains('\t') {
        return (text.to_string(), matches.to_vec());
    }
    // Where each byte of `text` lands in the display text.
    let mut map = Vec::with_capacity(text.len() + 1);
    let mut out = String::with_capacity(text.len() + 8);
    let mut column = 0;
    for c in text.chars() {
        for _ in 0..c.len_utf8() {
            map.push(out.len());
        }
        if c == '\t' {
            let width = TAB_WIDTH - column % TAB_WIDTH;
            out.extend(std::iter::repeat_n(' ', width));
            column += width;
        } else {
            out.push(c);
            column += 1;
        }
    }
    map.push(out.len());
    let moved = matches
        .iter()
        .map(|range| map[range.start.min(text.len())]..map[range.end.min(text.len())])
        .collect();
    (out, moved)
}

/// The syntax colours of `text`, a line of the file with these `spans`,
/// as ranges of its display text. Spans that don't fit it are left out.
pub fn display_spans(text: &str, spans: &[LineSpan]) -> Vec<(Range<usize>, HighlightKind)> {
    let (ranges, kinds): (Vec<_>, Vec<_>) = spans
        .iter()
        .filter(|span| text.is_char_boundary(span.range.start) && text.is_char_boundary(span.range.end))
        .map(|span| (span.range.clone(), span.kind))
        .unzip();
    display_text(text, &ranges).1.into_iter().zip(kinds).collect()
}

/// `colors` without the parts inside `matches` (in order, not
/// overlapping), which are drawn in their own style.
pub fn outside_matches(
    colors: Vec<(Range<usize>, HighlightKind)>,
    matches: &[Range<usize>],
) -> Vec<(Range<usize>, HighlightKind)> {
    let mut parts = Vec::with_capacity(colors.len());
    for (range, kind) in colors {
        let mut start = range.start;
        for found in matches.iter().filter(|found| found.start < range.end && found.end > range.start) {
            if found.start > start {
                parts.push((start..found.start, kind));
            }
            start = start.max(found.end);
        }
        if start < range.end {
            parts.push((start..range.end, kind));
        }
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widths_count_tabs_to_the_next_stop() {
        assert_eq!(display_width("abc"), 3);
        assert_eq!(display_width("a\tb"), TAB_WIDTH + 1);
        assert_eq!(display_width("perché"), 6);
        assert_eq!(display_width(&display_text("x\ty\tz", &[]).0), display_width("x\ty\tz"));
    }

    #[test]
    fn syntax_colours_follow_the_display_text() {
        let span = |range, kind| LineSpan { range, kind };
        let spans = [
            span(0..5, HighlightKind::Number),
            span(6..11, HighlightKind::Keyword),
            span(9..40, HighlightKind::String), // Not this text's.
        ];
        assert_eq!(
            display_spans("12:00 error", &spans),
            [(0..5, HighlightKind::Number), (6..11, HighlightKind::Keyword)]
        );
        // The tab takes three columns: what follows moves.
        assert_eq!(
            display_spans("12:00\terror", &spans),
            [(0..5, HighlightKind::Number), (8..13, HighlightKind::Keyword)]
        );
    }

    #[test]
    fn matches_are_cut_out_of_the_colours() {
        let colors = vec![(0..10, HighlightKind::Number), (12..20, HighlightKind::Keyword)];
        // Inside one colour, across two, and outside all.
        assert_eq!(
            outside_matches(colors.clone(), &[2..4, 8..14, 30..32]),
            [(0..2, HighlightKind::Number), (4..8, HighlightKind::Number), (14..20, HighlightKind::Keyword)]
        );
        assert_eq!(outside_matches(colors.clone(), &[0..20]), []);
        assert_eq!(outside_matches(colors.clone(), &[]), colors);
    }

    #[test]
    fn splits_like_a_shell() {
        assert_eq!(split_args("-i error").unwrap(), ["-i", "error"]);
        assert_eq!(
            split_args(r#"-E "disk (full|gone)" 'a b' c\ d"#).unwrap(),
            ["-E", "disk (full|gone)", "a b", "c d"]
        );
        assert_eq!(split_args("''").unwrap(), [""]);
        assert!(split_args("'open").is_err());
    }

    #[test]
    fn strips_colours_and_keeps_match_ranges() {
        let raw = "3:an \x1b[01;31m\x1b[Kerror\x1b[m\x1b[K here";
        let (text, matches) = strip_colors(raw);
        assert_eq!(text, "3:an error here");
        assert_eq!(matches, [5..10]);
    }

    #[test]
    fn parses_matches_context_and_separators() {
        let output = "2-before\n3:a \x1b[01;31mhit\x1b[m\n--\n9:\x1b[01;31mhit\x1b[m";
        // Input line n is file line n * 10.
        let rows = parse_output(output, |n| Some(n * 10));
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0].line, Some(10));
        assert!(rows[0].context);
        assert_eq!(rows[1].line, Some(20));
        assert_eq!(rows[1].text, "a hit");
        assert_eq!(rows[1].matches, [2..5]);
        assert!(!rows[1].context);
        assert_eq!(rows[2].line, None);
        assert_eq!(rows[3].matches, [0..3]);
    }

    #[test]
    fn file_rows_ignore_the_final_newline() {
        let rows = file_rows("a\r\nb\n");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].text, "a");
        assert_eq!(rows[1].line, Some(1));
    }

    #[test]
    fn expands_tabs_and_moves_matches() {
        let (text, matches) = display_text("\tab\tc", &[1..3, 4..5]);
        assert_eq!(text, "    ab  c");
        assert_eq!(matches, [4..6, 8..9]);
    }

    #[test]
    fn runs_grep_in_stages() {
        let file = file_rows("one error\ntwo\nthree Error\nfour error timeout\n");
        let first = run_grep("-i error", &file).unwrap();
        let lines: Vec<_> = first.iter().map(|row| row.line).collect();
        assert_eq!(lines, [Some(0), Some(2), Some(3)]);
        assert_eq!(first[1].matches, [6..11]);
        // The second stage keeps the file's line numbers.
        let second = run_grep("-v timeout", &first).unwrap();
        let lines: Vec<_> = second.iter().map(|row| row.line).collect();
        assert_eq!(lines, [Some(0), Some(2)]);
        // No match is an empty result, not an error.
        assert!(run_grep("nothing-like-this", &file).unwrap().is_empty());
        // A bad option is grep's error.
        assert!(run_grep("--no-such-option x", &file).is_err());
    }
}
