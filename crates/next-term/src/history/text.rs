//! The History view's text panel: the commit's details, message and the
//! selected file's diff, as lines of text that can be selected with the
//! mouse (by character; double-click: a word; triple-click: a line) and
//! copied.
//!
//! Each row has a prefix that isn't selectable (a field's name, the diff's
//! line numbers) and its text. Positions are (row, char) in the text, with
//! tabs already expanded, so a char is one column of the monospace font.

use std::ops::Range;

use nt_editor::{ChangeHunk, ChangedWords};
use nt_git::CommitDetails;

use super::{DiffRow, DiffRowKind};

/// How a row looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TextStyle {
    Plain,
    /// The message's first line.
    Title,
    /// Fields' values that matter less, notes.
    Hint,
    /// A file's name above its diff, a hunk's `@@` line.
    Header,
    Added,
    Removed,
}

/// A row that belongs to a review comment, shown under the lines it's about
/// (see `comments.rs`). It isn't part of the text: it can't be selected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Card {
    /// Which comment; `None` for the one being written.
    pub comment: Option<usize>,
    pub part: CardPart,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CardPart {
    Head,
    Body,
    Buttons,
    /// The card's lower edge.
    Foot,
    /// The space under a card.
    Gap,
    /// Room for the text box, which is drawn over these rows.
    Draft,
}

/// One row of the panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct TextRow {
    /// Shown before the text, not selectable.
    pub prefix: String,
    /// The text, tabs expanded.
    pub text: String,
    pub style: TextStyle,
    /// In a diff: the line's number in the file (a removed one's: before).
    pub line: Option<usize>,
    /// The changed words of an edited line, as ranges of chars.
    pub words: Vec<Range<usize>>,
    pub card: Option<Card>,
}

impl TextRow {
    pub fn new(prefix: impl Into<String>, text: impl Into<String>, style: TextStyle) -> Self {
        Self {
            prefix: prefix.into(),
            text: crate::analyze::display_text(&text.into(), &[]).0,
            style,
            line: None,
            words: Vec::new(),
            card: None,
        }
    }

    /// Whether the row is an added or removed line.
    pub fn is_change(&self) -> bool {
        self.line.is_some() && matches!(self.style, TextStyle::Added | TextStyle::Removed)
    }

    /// The row as a diff has it: a line of code after its sign.
    pub fn as_diff(&self) -> String {
        let sign = match self.style {
            _ if self.line.is_none() => "",
            TextStyle::Added => "+",
            TextStyle::Removed => "-",
            _ => " ",
        };
        format!("{sign}{}", self.text)
    }

    /// Chars in the text.
    pub fn len(&self) -> usize {
        self.text.chars().count()
    }
}

/// A place in the panel: row and char.
pub(super) type TextPosition = (usize, usize);

/// Builds the panel's rows: details, message, then the diff of `file`.
pub(super) fn rows(details: &CommitDetails, file: Option<&str>, diff: &[DiffRow]) -> Vec<TextRow> {
    let field = |name: &str, value: String| TextRow::new(format!(" {name:<10}"), value, TextStyle::Plain);
    let mut rows = vec![
        field("Commit", details.id.clone()),
        field(
            "Author",
            format!("{} <{}>  {}", details.author, details.email, details.author_date),
        ),
    ];
    if details.committer != details.author || details.commit_date != details.author_date {
        rows.push(field(
            "Committer",
            format!("{}  {}", details.committer, details.commit_date),
        ));
    }
    if !details.parents.is_empty() {
        rows.push(field("Parents", details.parents.join(" ")));
    }
    rows.push(TextRow::new("", "", TextStyle::Plain));
    for (index, line) in details.message.lines().enumerate() {
        let style = if index == 0 { TextStyle::Title } else { TextStyle::Plain };
        rows.push(TextRow::new(" ", line, style));
    }
    add_diff(&mut rows, file, diff);
    rows
}

/// The diff alone, for a review: the file's name is above it already.
pub(super) fn diff_only(diff: &[DiffRow]) -> Vec<TextRow> {
    let mut rows = Vec::new();
    add_diff(&mut rows, None, diff);
    rows
}

/// Marks the words that differ, where removed lines were replaced by
/// similar ones.
fn mark_words(rows: &mut [TextRow]) {
    let run = |rows: &[TextRow], from: usize, style: TextStyle| {
        rows[from..].iter().take_while(|row| row.line.is_some() && row.style == style).count()
    };
    let mut at = 0;
    while at < rows.len() {
        let removed = run(rows, at, TextStyle::Removed);
        let added = run(rows, at + removed, TextStyle::Added);
        if removed > 0 && added > 0 {
            let text = |rows: &[TextRow]| rows.iter().map(|row| row.text.clone()).collect::<Vec<_>>();
            let (old, new) = (text(&rows[at..at + removed]), text(&rows[at + removed..at + removed + added]));
            let hunk = ChangeHunk { new_start: 0, new_len: added, old_start: 0, old_lines: old };
            let words = ChangedWords::of(&hunk, &new);
            for (row, words) in rows[at..].iter_mut().zip(words.old.into_iter().chain(words.new)) {
                row.words = words;
            }
        }
        at += (removed + added).max(1);
    }
}

fn add_diff(rows: &mut Vec<TextRow>, file: Option<&str>, diff: &[DiffRow]) {
    if let Some(file) = file {
        rows.push(TextRow::new("", "", TextStyle::Plain));
        rows.push(TextRow::new(" ", file, TextStyle::Header));
    }
    let number = |n: Option<usize>| n.map_or("    ".to_string(), |n| format!("{n:>4}"));
    for row in diff {
        let (sign, style) = match row.kind {
            DiffRowKind::Added => ("+", TextStyle::Added),
            DiffRowKind::Removed => ("-", TextStyle::Removed),
            DiffRowKind::Context => (" ", TextStyle::Plain),
            DiffRowKind::Hunk => {
                rows.push(TextRow::new(" ", row.text.clone(), TextStyle::Header));
                continue;
            }
            DiffRowKind::Note => {
                rows.push(TextRow::new(" ", row.text.clone(), TextStyle::Hint));
                continue;
            }
        };
        let prefix = format!(" {} {} {sign} ", number(row.old_line), number(row.new_line));
        rows.push(TextRow { line: row.new_line.or(row.old_line), ..TextRow::new(prefix, row.text.clone(), style) });
    }
    mark_words(rows);
}

/// The selection between `anchor` and `head`, start first.
pub(super) fn ordered(anchor: TextPosition, head: TextPosition) -> (TextPosition, TextPosition) {
    if anchor <= head { (anchor, head) } else { (head, anchor) }
}

/// The selected chars of row `row` (a char range), if any.
pub(super) fn selected_in_row(
    start: TextPosition,
    end: TextPosition,
    row: usize,
    length: usize,
) -> Option<Range<usize>> {
    if row < start.0 || row > end.0 {
        return None;
    }
    let from = if row == start.0 { start.1.min(length) } else { 0 };
    let to = if row == end.0 { end.1.min(length) } else { length };
    // A selection spanning rows also takes their line ends: shown as a
    // selected empty line when the row is empty.
    (from < to || (row != end.0 && from == to)).then_some(from..to)
}

/// The text between two positions, lines joined with newlines.
pub(super) fn selected_text(rows: &[TextRow], start: TextPosition, end: TextPosition) -> String {
    let mut text = String::new();
    for row in start.0..=end.0.min(rows.len().saturating_sub(1)) {
        if rows[row].card.is_some() {
            continue;
        }
        let line = &rows[row].text;
        let length = rows[row].len();
        let from = if row == start.0 { start.1.min(length) } else { 0 };
        let to = if row == end.0 { end.1.min(length) } else { length };
        text.extend(line.chars().skip(from).take(to.saturating_sub(from)));
        if row != end.0 {
            text.push('\n');
        }
    }
    text
}

/// The word around char `column` of `text` (letters, digits, `_`), or
/// the single char there.
pub(super) fn word_at(text: &str, column: usize) -> Range<usize> {
    let chars: Vec<char> = text.chars().collect();
    if column >= chars.len() {
        return chars.len()..chars.len();
    }
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    if !is_word(chars[column]) {
        return column..column + 1;
    }
    let start = (0..column).rev().take_while(|&i| is_word(chars[i])).last().unwrap_or(column);
    let end = (column..chars.len()).take_while(|&i| is_word(chars[i])).last().unwrap_or(column) + 1;
    start..end
}

/// The byte range in `text` of char range `chars`.
pub(super) fn byte_range(text: &str, chars: Range<usize>) -> Range<usize> {
    let byte = |index: usize| text.char_indices().nth(index).map_or(text.len(), |(at, _)| at);
    byte(chars.start)..byte(chars.end)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows_of(lines: &[&str]) -> Vec<TextRow> {
        lines.iter().map(|line| TextRow::new("", *line, TextStyle::Plain)).collect()
    }

    #[test]
    fn copies_across_rows() {
        let rows = rows_of(&["hello world", "second", "third line"]);
        assert_eq!(selected_text(&rows, (0, 6), (0, 11)), "world");
        assert_eq!(selected_text(&rows, (0, 6), (2, 5)), "world\nsecond\nthird");
        assert_eq!(selected_text(&rows, (1, 0), (1, 99)), "second");
    }

    #[test]
    fn comments_between_lines_are_not_copied() {
        let mut rows = rows_of(&["first", "a comment", "second"]);
        rows[1].card = Some(Card { comment: Some(0), part: CardPart::Body });
        assert_eq!(selected_text(&rows, (0, 0), (2, 6)), "first\nsecond");
    }

    #[test]
    fn the_words_that_differ_are_marked() {
        let row = |kind, text: &str, old_line, new_line| DiffRow { kind, text: text.into(), old_line, new_line };
        let rows = diff_only(&[
            row(DiffRowKind::Context, "fn step() {", Some(1), Some(1)),
            row(DiffRowKind::Removed, "\tlet next = old + step;", Some(2), None),
            row(DiffRowKind::Added, "\tlet next = new + step;", None, Some(2)),
            row(DiffRowKind::Added, "\tcompletely(different)", None, Some(3)),
        ]);
        let marked = |row: &TextRow| {
            row.words.iter().map(|words| row.text[byte_range(&row.text, words.clone())].to_string()).collect::<Vec<_>>()
        };
        assert!(rows[0].words.is_empty());
        assert_eq!(marked(&rows[1]), ["old"], "in the text with its tabs expanded");
        assert_eq!(marked(&rows[2]), ["new"]);
        assert!(rows[3].words.is_empty());
    }

    #[test]
    fn selection_per_row() {
        let (start, end) = ordered((2, 3), (0, 4));
        assert_eq!((start, end), ((0, 4), (2, 3)));
        assert_eq!(selected_in_row(start, end, 0, 10), Some(4..10));
        assert_eq!(selected_in_row(start, end, 1, 6), Some(0..6));
        assert_eq!(selected_in_row(start, end, 2, 10), Some(0..3));
        assert_eq!(selected_in_row(start, end, 3, 10), None);
        // Nothing selected on the row: no highlight.
        assert_eq!(selected_in_row((0, 2), (0, 2), 0, 5), None);
    }

    #[test]
    fn words_and_bytes() {
        assert_eq!(word_at("let my_var = 1;", 6), 4..10);
        assert_eq!(word_at("a = b", 2), 2..3);
        assert_eq!(byte_range("héllo", 1..3), 1..4);
    }

    #[test]
    fn tabs_are_expanded() {
        assert_eq!(TextRow::new("", "\tx", TextStyle::Plain).text, "    x");
    }
}
