//! Which words of a changed line differ, so that a small edit in a long
//! line can be shown at a glance.

use std::ops::Range;

use similar::{DiffTag, capture_diff_slices, Algorithm};

use crate::ChangeHunk;

/// Lines sharing less than this part of their text are different lines, not
/// an edit of one: marking what little they share only confuses.
const ALIKE: f32 = 0.5;
/// Changes with more lines than this are compared line by line only.
const MAX_LINES: usize = 200;
/// The same for lines of more chars than this (minified files).
const MAX_CHARS: usize = 2000;

/// The changed words of a change, as ranges of chars of each line. A line
/// that has none is new (or gone) as a whole.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChangedWords {
    pub old: Vec<Vec<Range<usize>>>,
    pub new: Vec<Vec<Range<usize>>>,
}

impl ChangedWords {
    /// Compares the old lines of `hunk` with `new`, its lines now.
    pub fn of(hunk: &ChangeHunk, new: &[String]) -> Self {
        let old = &hunk.old_lines;
        let mut words = Self { old: vec![Vec::new(); old.len()], new: vec![Vec::new(); new.len()] };
        if old.len() > MAX_LINES || new.len() > MAX_LINES {
            return words;
        }
        // Each old line with the most similar new one, keeping the order.
        let mut from = 0;
        for (index, line) in old.iter().enumerate() {
            let best = (from..new.len())
                .map(|candidate| (candidate, compare(line, &new[candidate])))
                .filter(|(_, comparison)| comparison.alike >= ALIKE)
                // Of equally similar ones, the first.
                .reduce(|best, other| if other.1.alike > best.1.alike { other } else { best });
            if let Some((candidate, comparison)) = best {
                words.old[index] = comparison.old;
                words.new[candidate] = comparison.new;
                from = candidate + 1;
            }
        }
        words
    }
}

struct Comparison {
    /// How much of the text (without spaces) is in both, from 0 to 1.
    alike: f32,
    old: Vec<Range<usize>>,
    new: Vec<Range<usize>>,
}

fn compare(old: &str, new: &str) -> Comparison {
    let mut result = Comparison { alike: 0.0, old: Vec::new(), new: Vec::new() };
    if old.len() > MAX_CHARS || new.len() > MAX_CHARS {
        return result;
    }
    let (old, new) = (tokens(old), tokens(new));
    let size = |tokens: &[Token]| tokens.iter().filter(|token| !token.is_space()).map(|token| token.range.len()).sum::<usize>();
    let total = size(&old) + size(&new);
    let texts = |tokens: &[Token]| tokens.iter().map(|token| token.text.clone()).collect::<Vec<_>>();
    let mut same = 0;
    for operation in capture_diff_slices(Algorithm::Myers, &texts(&old), &texts(&new)) {
        let (tag, old_range, new_range) = operation.as_tag_tuple();
        if tag == DiffTag::Equal {
            same += 2 * size(&old[old_range]);
            continue;
        }
        for (tokens, range, marks) in [(&old, old_range, &mut result.old), (&new, new_range, &mut result.new)] {
            mark(tokens, range, marks);
        }
    }
    result.alike = if total == 0 { 0.0 } else { same as f32 / total as f32 };
    result
}

/// Marks tokens `range`, without the spaces around them: another
/// indentation is no other word. Words next to each other get one mark.
fn mark(tokens: &[Token], range: Range<usize>, marks: &mut Vec<Range<usize>>) {
    let words = || range.clone().filter(|&index| !tokens[index].is_space());
    let (Some(first), Some(last)) = (words().next(), words().next_back()) else { return };
    let (start, end) = (tokens[first].range.start, tokens[last].range.end);
    let joined = first.checked_sub(1).is_some_and(|before| {
        let gap = &tokens[before];
        gap.is_space() && marks.last().is_some_and(|mark| mark.end == gap.range.start)
    });
    match marks.last_mut() {
        Some(mark) if joined => mark.end = end,
        _ => marks.push(start..end),
    }
}

struct Token {
    text: String,
    range: Range<usize>,
}

impl Token {
    fn is_space(&self) -> bool {
        self.text.starts_with(char::is_whitespace)
    }
}

/// Words, runs of spaces, and every other char by itself.
fn tokens(line: &str) -> Vec<Token> {
    let kind = |ch: char| {
        if ch.is_alphanumeric() || ch == '_' {
            1
        } else if ch.is_whitespace() {
            2
        } else {
            0
        }
    };
    let mut tokens: Vec<Token> = Vec::new();
    let mut last = 0;
    for (index, ch) in line.chars().enumerate() {
        match tokens.last_mut() {
            Some(token) if kind(ch) != 0 && kind(ch) == last => {
                token.text.push(ch);
                token.range.end = index + 1;
            }
            _ => tokens.push(Token { text: ch.to_string(), range: index..index + 1 }),
        }
        last = kind(ch);
    }
    tokens
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(old: &[&str], new: &[&str]) -> (Vec<Vec<String>>, Vec<Vec<String>>) {
        let lines = |lines: &[&str]| lines.iter().map(|line| line.to_string()).collect::<Vec<_>>();
        let (old, new) = (lines(old), lines(new));
        let hunk = ChangeHunk { new_start: 0, new_len: new.len(), old_start: 0, old_lines: old.clone() };
        let words = ChangedWords::of(&hunk, &new);
        let text = |lines: &[String], marks: Vec<Vec<Range<usize>>>| {
            lines
                .iter()
                .zip(marks)
                .map(|(line, marks)| {
                    marks.into_iter().map(|mark| line.chars().skip(mark.start).take(mark.len()).collect()).collect()
                })
                .collect()
        };
        (text(&old, words.old), text(&new, words.new))
    }

    #[test]
    fn only_the_words_that_differ_are_marked() {
        let (old, new) = words(&["    let size = width + 10;"], &["    let size = height + 10;"]);
        assert_eq!(old, [["width"]]);
        assert_eq!(new, [["height"]]);
        // Chars, not bytes.
        let (_, new) = words(&["é = \"café\" + old"], &["é = \"café\" + new"]);
        assert_eq!(new, [["new"]]);
    }

    #[test]
    fn indentation_is_not_a_word() {
        let (old, new) = words(&["        self.focused = pane;"], &["    self.focused = pane;"]);
        assert!(old[0].is_empty() && new[0].is_empty());
        // Two words in a row are one mark.
        let (_, new) = words(&["a(b, c, d) {"], &["a(b, c, d) or else {"]);
        assert_eq!(new, [["or else"]]);
    }

    #[test]
    fn different_lines_are_not_compared() {
        let (old, new) = words(&["match self.neighbor() {"], &["return false;"]);
        assert!(old[0].is_empty() && new[0].is_empty());
    }

    #[test]
    fn a_line_is_compared_with_its_edit() {
        // A line was added above the edited one.
        let (old, new) = words(&["foo(first, second);"], &["// Why.", "foo(first, third);"]);
        assert_eq!(old, [["second"]]);
        assert!(new[0].is_empty());
        assert_eq!(new[1], ["third"]);
    }
}
