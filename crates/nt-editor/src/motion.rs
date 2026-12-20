//! Cursor positions and word motions.
//!
//! A [`Position`] is a line and a column, both counted from 0, with the
//! column counted in chars. Word motions (`w`, `b`, `e` in Vim) work on the
//! text as one long sequence of chars, treating a line break as whitespace,
//! so they move across lines naturally.

use crate::buffer::Buffer;

/// A place in the text: line and column, both 0-based, column in chars.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct Position {
    pub line: usize,
    pub column: usize,
}

impl Position {
    pub fn new(line: usize, column: usize) -> Self {
        Self { line, column }
    }

    /// The char index of this position in `buffer`.
    pub fn to_index(self, buffer: &Buffer) -> usize {
        let column = self.column.min(buffer.line_len(self.line));
        buffer.line_start(self.line) + column
    }

    /// The position of char index `index` in `buffer`.
    pub fn from_index(index: usize, buffer: &Buffer) -> Self {
        let index = index.min(buffer.len_chars());
        let line = buffer.char_to_line(index);
        Self {
            line,
            column: index - buffer.line_start(line),
        }
    }
}

/// What a char is, for word motions: Vim treats runs of word characters
/// and runs of punctuation as separate "words".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CharClass {
    Whitespace,
    Word,
    Punctuation,
}

fn class_of(ch: char) -> CharClass {
    if ch.is_whitespace() {
        CharClass::Whitespace
    } else if ch.is_alphanumeric() || ch == '_' {
        CharClass::Word
    } else {
        CharClass::Punctuation
    }
}

/// `w`: the start of the next word after char `index`.
pub fn next_word_start(buffer: &Buffer, index: usize) -> usize {
    let end = buffer.len_chars();
    let mut i = index;
    // Skip the rest of the current word (if on one)...
    if let Some(ch) = buffer.char_at(i) {
        let class = class_of(ch);
        if class != CharClass::Whitespace {
            while i < end && buffer.char_at(i).map(class_of) == Some(class) {
                i += 1;
            }
        }
    }
    // ...then any whitespace, including line breaks.
    while i < end && buffer.char_at(i).map(class_of) == Some(CharClass::Whitespace) {
        i += 1;
    }
    i.min(end)
}

/// `b`: the start of the word before char `index` (or of the current word,
/// if `index` is inside one).
pub fn previous_word_start(buffer: &Buffer, index: usize) -> usize {
    let mut i = index;
    // Step back over whitespace...
    while i > 0 && buffer.char_at(i - 1).map(class_of) == Some(CharClass::Whitespace) {
        i -= 1;
    }
    // ...then to the start of the word found there.
    if i > 0 {
        let class = buffer.char_at(i - 1).map(class_of);
        while i > 0 && buffer.char_at(i - 1).map(class_of) == class {
            i -= 1;
        }
    }
    i
}

/// `e`: the last char of the current or next word after char `index`.
pub fn word_end(buffer: &Buffer, index: usize) -> usize {
    let end = buffer.len_chars();
    if end == 0 {
        return 0;
    }
    let mut i = index + 1;
    // Skip whitespace...
    while i < end && buffer.char_at(i).map(class_of) == Some(CharClass::Whitespace) {
        i += 1;
    }
    // ...then move to the last char of the word.
    if let Some(class) = buffer.char_at(i).map(class_of) {
        while i + 1 < end && buffer.char_at(i + 1).map(class_of) == Some(class) {
            i += 1;
        }
    }
    i.min(end - 1)
}

/// `^`: column of the first non-blank char on `line` (0 if the line is blank).
pub fn first_non_blank(buffer: &Buffer, line: usize) -> usize {
    buffer
        .line(line)
        .chars()
        .position(|ch| !ch.is_whitespace())
        .unwrap_or(0)
}

/// The leading whitespace of `line` (copied to new lines when pressing Enter).
pub fn indentation(buffer: &Buffer, line: usize) -> String {
    buffer
        .line(line)
        .chars()
        .take_while(|ch| *ch == ' ' || *ch == '\t')
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_motions_cross_punctuation_and_lines() {
        let buffer = Buffer::from_text("foo.bar baz\n  qux", "x");
        // w: "foo" -> "." -> "bar" -> "baz" -> "qux"
        assert_eq!(next_word_start(&buffer, 0), 3);
        assert_eq!(next_word_start(&buffer, 3), 4);
        assert_eq!(next_word_start(&buffer, 4), 8);
        assert_eq!(next_word_start(&buffer, 8), 14);
        // b goes back the same way.
        assert_eq!(previous_word_start(&buffer, 14), 8);
        assert_eq!(previous_word_start(&buffer, 8), 4);
        // e: end of "foo", then of "."
        assert_eq!(word_end(&buffer, 0), 2);
        assert_eq!(word_end(&buffer, 2), 3);
    }

    #[test]
    fn positions_round_trip() {
        let buffer = Buffer::from_text("ab\ncde", "x");
        let position = Position::new(1, 2);
        assert_eq!(position.to_index(&buffer), 5);
        assert_eq!(Position::from_index(5, &buffer), position);
    }

    #[test]
    fn indentation_helpers() {
        let buffer = Buffer::from_text("    let x;", "x");
        assert_eq!(first_non_blank(&buffer, 0), 4);
        assert_eq!(indentation(&buffer, 0), "    ");
    }
}
