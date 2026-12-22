//! Laying out one editor line for display.
//!
//! A line of the file isn't drawn exactly as stored:
//! - tabs are expanded to spaces, up to the next tab stop;
//! - with "render whitespace" on, spaces show as a faint `·` and tabs as a
//!   faint `→` followed by spaces (like VS Code);
//! - each piece of text gets a style: its syntax kind, whether it's
//!   selected, whether the block cursor is on it, whether it's whitespace.
//!
//! [`layout_line`] does this and also records, for every char of the
//! original line, which display column it lands in, so the cursor and mouse
//! clicks can be placed correctly. It's plain logic (no drawing), so it's
//! unit-tested here; `editor_view.rs` turns the result into GPU text.

use std::ops::Range;

use nt_syntax::{HighlightKind, LineSpan};

/// How many columns a tab takes.
pub const TAB_WIDTH: usize = 4;

/// Shown in place of a space when rendering whitespace.
const SPACE_MARK: char = '·';

/// Shown at the start of a tab when rendering whitespace.
const TAB_MARK: char = '→';

/// A stretch of display text that looks the same throughout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    /// Byte range in [`DisplayLine::text`].
    pub range: Range<usize>,
    /// Syntax colour, if highlighted.
    pub kind: Option<HighlightKind>,
    /// Inside the Visual-mode selection (but not under the block cursor).
    pub selected: bool,
    /// Under the block cursor (drawn in a contrasting colour).
    pub under_cursor: bool,
    /// A whitespace mark (`·` or `→`), drawn faintly.
    pub whitespace: bool,
}

/// A line ready to draw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayLine {
    /// The text with tabs expanded.
    pub text: String,
    /// Display column of each char of the original line, plus one extra
    /// entry for the position just after the last char.
    pub columns: Vec<usize>,
    /// Styled stretches covering `text`.
    pub segments: Vec<Segment>,
}

impl DisplayLine {
    /// Draws the comments within `words` (ranges of chars) like other text:
    /// changed words have a stronger ground, faint text is lost on it.
    pub fn brighten_comments(&mut self, words: &[Range<usize>]) {
        // Every column is one char of the text.
        let byte = |index: usize| {
            self.text.char_indices().nth(self.column_of(index)).map_or(self.text.len(), |(byte, _)| byte)
        };
        let words: Vec<_> = words.iter().map(|word| byte(word.start)..byte(word.end)).collect();
        for word in words {
            let mut split = Vec::with_capacity(self.segments.len() + 2);
            for segment in self.segments.drain(..) {
                let (start, end) = (segment.range.start.max(word.start), segment.range.end.min(word.end));
                if segment.kind != Some(HighlightKind::Comment) || start >= end {
                    split.push(segment);
                    continue;
                }
                let parts = [(segment.range.start..start, segment.kind), (start..end, None), (end..segment.range.end, segment.kind)];
                split.extend(
                    parts
                        .into_iter()
                        .filter(|(range, _)| !range.is_empty())
                        .map(|(range, kind)| Segment { range, kind, ..segment.clone() }),
                );
            }
            self.segments = split;
        }
    }

    /// The display column of original char `index` (clamped to line end).
    pub fn column_of(&self, index: usize) -> usize {
        self.columns[index.min(self.columns.len() - 1)]
    }

    /// The original char under display column `column` (for mouse clicks).
    pub fn index_at(&self, column: usize) -> usize {
        // The last char whose display column is at or before `column`.
        self.columns
            .iter()
            .rposition(|&start| start <= column)
            .unwrap_or(0)
            .min(self.columns.len() - 1)
    }
}

/// Lays out `raw` (a line without its line ending).
///
/// - `spans`: syntax highlighting, as byte ranges of `raw`, in order;
/// - `selected`: selected chars of `raw` (char indices), if any;
/// - `cursor`: char index under a block cursor, if any;
/// - `show_whitespace`: draw spaces and tabs as visible marks.
///
/// Marks take exactly the room the whitespace would, so columns (and the
/// cursor position) are the same either way.
pub fn layout_line(
    raw: &str,
    spans: &[LineSpan],
    selected: Option<Range<usize>>,
    cursor: Option<usize>,
    show_whitespace: bool,
) -> DisplayLine {
    let mut text = String::with_capacity(raw.len());
    let mut columns = Vec::with_capacity(raw.len() + 1);
    let mut segments: Vec<Segment> = Vec::new();
    let mut column = 0;
    let mut span_index = 0;

    for (char_index, (byte, ch)) in raw.char_indices().enumerate() {
        columns.push(column);

        // The syntax span covering this byte (spans are in order).
        while span_index < spans.len() && spans[span_index].range.end <= byte {
            span_index += 1;
        }
        let kind = spans
            .get(span_index)
            .filter(|span| span.range.start <= byte)
            .map(|span| span.kind);
        let under_cursor = cursor == Some(char_index);
        // The cursor wins: the selection's background would hide the block
        // and leave its letter dark on dark.
        let is_selected = !under_cursor
            && selected
                .as_ref()
                .is_some_and(|range| range.contains(&char_index));

        // A tab becomes spaces up to the next tab stop.
        let start = text.len();
        let whitespace = show_whitespace && (ch == ' ' || ch == '\t');
        match ch {
            '\t' => {
                let width = TAB_WIDTH - column % TAB_WIDTH;
                let first = if show_whitespace { TAB_MARK } else { ' ' };
                text.push(first);
                text.extend(std::iter::repeat_n(' ', width - 1));
                column += width;
            }
            ' ' if show_whitespace => {
                text.push(SPACE_MARK);
                column += 1;
            }
            ch => {
                text.push(ch);
                column += 1;
            }
        }
        let end = text.len();

        // Extend the previous segment if it looks the same.
        match segments.last_mut() {
            Some(last)
                if last.kind == kind
                    && last.selected == is_selected
                    && last.under_cursor == under_cursor
                    && last.whitespace == whitespace =>
            {
                last.range.end = end;
            }
            _ => segments.push(Segment {
                range: start..end,
                kind,
                selected: is_selected,
                under_cursor,
                whitespace,
            }),
        }
    }
    columns.push(column);

    DisplayLine {
        text,
        columns,
        segments,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabs_expand_to_the_next_stop() {
        let line = layout_line("a\tb", &[], None, None, false);
        assert_eq!(line.text, "a   b");
        assert_eq!(line.columns, vec![0, 1, 4, 5]);
        // Clicking in the middle of the tab lands on the tab.
        assert_eq!(line.index_at(2), 1);
        assert_eq!(line.column_of(2), 4);
    }

    #[test]
    fn changed_words_of_a_comment_are_plain_text() {
        let spans = [LineSpan { range: 0..11, kind: HighlightKind::Comment }];
        let mut line = layout_line("// old word", &spans, None, None, false);
        line.brighten_comments(&[3..6]);
        let shown: Vec<_> = line.segments.iter().map(|s| (&line.text[s.range.clone()], s.kind)).collect();
        let comment = Some(HighlightKind::Comment);
        assert_eq!(shown, vec![("// ", comment), ("old", None), (" word", comment)]);
    }

    #[test]
    fn segments_follow_syntax_selection_and_cursor() {
        let spans = [LineSpan {
            range: 0..2,
            kind: HighlightKind::Keyword,
        }];
        let line = layout_line("fn x", &spans, Some(3..4), Some(0), false);
        let summary: Vec<_> = line
            .segments
            .iter()
            .map(|s| {
                (
                    &line.text[s.range.clone()],
                    s.kind,
                    s.selected,
                    s.under_cursor,
                )
            })
            .collect();
        assert_eq!(
            summary,
            vec![
                ("f", Some(HighlightKind::Keyword), false, true),
                ("n", Some(HighlightKind::Keyword), false, false),
                (" ", None, false, false),
                ("x", None, true, false),
            ]
        );
    }

    #[test]
    fn the_block_cursor_shows_over_the_selection() {
        let line = layout_line("word", &[], Some(0..4), Some(3), false);
        let looks: Vec<_> = line
            .segments
            .iter()
            .map(|s| (s.range.clone(), s.selected, s.under_cursor))
            .collect();
        assert_eq!(looks, vec![(0..3, true, false), (3..4, false, true)]);
    }

    #[test]
    fn whitespace_marks_keep_the_same_columns() {
        let line = layout_line("\tif  x", &[], None, None, true);
        assert_eq!(line.text, "→   if··x");
        assert_eq!(line.columns, vec![0, 4, 5, 6, 7, 8, 9]);
        // The marks are their own (faint) segments.
        let marks: Vec<_> = line
            .segments
            .iter()
            .filter(|s| s.whitespace)
            .map(|s| &line.text[s.range.clone()])
            .collect();
        assert_eq!(marks, vec!["→   ", "··"]);
    }

    #[test]
    fn empty_lines_have_one_column_entry() {
        let line = layout_line("", &[], None, None, false);
        assert_eq!(line.columns, vec![0]);
        assert_eq!(line.index_at(10), 0);
    }
}
