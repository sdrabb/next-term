//! The text of a notes page, and what each key does to it (no drawing, so
//! it's tested here; `page_editor.rs` shows it).
//!
//! The text is Zim's, line by line. The markup that says what a line is (a
//! heading's `===`, a checkbox's `[ ]`) isn't seen, so the cursor never goes
//! into it: a position is always in a line's own text.
//!
//! **Done.** In a note with a "Done" heading, and in one called "To do", the
//! checkboxes ticked move under that heading, which is folded until it's
//! clicked. In other notes they stay where they are.

use std::ops::Range;

use crate::zim_markup::{self, Check, Kind, Line, Marker, parse_line};

/// The heading the ticked boxes go under, and the note that gets one.
pub const DONE: &str = "Done";
pub const TODO: &str = "To do";

const MAX_UNDO: usize = 200;

/// A place in the page: a line, and a byte of it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Place {
    pub line: usize,
    pub at: usize,
}

impl Place {
    pub fn new(line: usize, at: usize) -> Self {
        Self { line, at }
    }
}

/// What the last change was: more of the same is one undo step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Change {
    Typing,
    Deleting,
    Other,
}

#[derive(Debug, Clone)]
struct Snapshot {
    lines: Vec<String>,
    cursor: Place,
}

#[derive(Debug, Clone)]
pub struct PageText {
    /// Zim's header, kept as it is.
    header: String,
    lines: Vec<String>,
    kinds: Vec<Line>,
    cursor: Place,
    /// Where the selection started, if there is one.
    anchor: Option<Place>,
    /// The "Done" part is folded.
    folded: bool,
    final_newline: bool,
    crlf: bool,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    last: Change,
    version: u64,
}

impl PageText {
    pub fn new(text: &str) -> Self {
        // Only if every line ends so: else they're left as they are.
        let crlf = text.contains('\n') && text.matches("\r\n").count() == text.matches('\n').count();
        let text = if crlf { text.replace("\r\n", "\n") } else { text.to_string() };
        let header_lines = crate::notebook::body_start(&text);
        let header: String = text.split_inclusive('\n').take(header_lines).collect();
        let body = &text[header.len()..];
        let final_newline = body.ends_with('\n');
        let lines: Vec<String> = body.strip_suffix('\n').unwrap_or(body).split('\n').map(str::to_string).collect();
        let mut page = Self {
            header,
            lines,
            kinds: Vec::new(),
            cursor: Place::default(),
            anchor: None,
            folded: true,
            final_newline,
            crlf,
            undo: Vec::new(),
            redo: Vec::new(),
            last: Change::Other,
            version: 0,
        };
        page.parse();
        page.cursor = page.start_of(0);
        page
    }

    /// The file has `text` now (it changed elsewhere). It can be undone.
    pub fn set_text(&mut self, text: &str) {
        let new = Self::new(text);
        self.begin(Change::Other);
        self.lines = new.lines;
        self.header = new.header;
        self.final_newline = new.final_newline;
        self.crlf = new.crlf;
        let folded = self.folded;
        self.finish(self.cursor);
        if folded {
            self.fold_done(true);
        }
    }

    /// The whole file.
    pub fn text(&self) -> String {
        let mut text = self.header.clone();
        text.push_str(&self.lines.join("\n"));
        if self.final_newline {
            text.push('\n');
        }
        if self.crlf { text.replace('\n', "\r\n") } else { text }
    }

    /// Bumped by every change.
    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    pub fn line(&self, line: usize) -> (&str, &Line) {
        (&self.lines[line], &self.kinds[line])
    }

    pub fn cursor(&self) -> Place {
        self.cursor
    }

    /// The title: the first line, if it's a level 1 heading.
    pub fn title(&self) -> Option<&str> {
        self.has_title().then(|| self.words_of(0).trim())
    }

    pub fn has_title(&self) -> bool {
        self.kinds[0].kind == Kind::Heading(1)
    }

    /// Gives a page without a title its first words as one; `false` if it
    /// has none.
    pub fn title_from_words(&mut self) -> bool {
        let words = (0..self.lines.len())
            .map(|line| zim_markup::show(&self.lines[line], self.kinds[line].text.clone(), None).text)
            .find(|words| words.chars().any(char::is_alphanumeric));
        let (Some(words), true) = (words, self.has_title()) else { return false };
        let title = words.split_whitespace().take(6).collect::<Vec<_>>().join(" ");
        self.begin(Change::Other);
        self.lines[0] = format!("====== {title} ======");
        self.finish(self.cursor);
        true
    }

    /// The line of the body that is line `line` of the file.
    pub fn line_of_file(&self, line: usize) -> usize {
        line.saturating_sub(self.header.matches('\n').count()).min(self.lines.len() - 1)
    }

    /// A line without the markup of its kind.
    fn words_of(&self, line: usize) -> &str {
        &self.lines[line][self.kinds[line].text.clone()]
    }

    fn start_of(&self, line: usize) -> Place {
        Place::new(line, self.kinds[line].text.start)
    }

    fn end_of(&self, line: usize) -> Place {
        Place::new(line, self.kinds[line].text.end)
    }

    /// The nearest place there is.
    fn clamp(&self, place: Place) -> Place {
        let line = place.line.min(self.lines.len() - 1);
        let text = &self.kinds[line].text;
        let mut at = place.at.clamp(text.start, text.end);
        while !self.lines[line].is_char_boundary(at) {
            at -= 1;
        }
        Place::new(line, at)
    }

    fn parse(&mut self) {
        let mut verbatim = false;
        self.kinds = self
            .lines
            .iter()
            .map(|line| {
                let parsed = parse_line(line, verbatim);
                if parsed.kind == Kind::Fence {
                    verbatim = !verbatim;
                }
                parsed
            })
            .collect();
    }

    // ----- Changes and undo -----------------------------------------------------------

    /// Call before a change: remembers the text for undo.
    fn begin(&mut self, change: Change) {
        if change == Change::Other || change != self.last {
            self.undo.push(Snapshot { lines: self.lines.clone(), cursor: self.cursor });
            if self.undo.len() > MAX_UNDO {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
        self.last = change;
    }

    /// Call after a change, with where the cursor is now.
    fn finish(&mut self, cursor: Place) {
        self.version += 1;
        self.parse();
        self.anchor = None;
        self.cursor = self.clamp(cursor);
        self.show_line(self.cursor.line);
    }

    pub fn undo(&mut self) {
        if let Some(before) = self.undo.pop() {
            self.redo.push(Snapshot { lines: std::mem::replace(&mut self.lines, before.lines), cursor: self.cursor });
            self.last = Change::Other;
            self.finish(before.cursor);
        }
    }

    pub fn redo(&mut self) {
        if let Some(after) = self.redo.pop() {
            self.undo.push(Snapshot { lines: std::mem::replace(&mut self.lines, after.lines), cursor: self.cursor });
            self.last = Change::Other;
            self.finish(after.cursor);
        }
    }

    // ----- Moving and selecting ----------------------------------------------------------

    pub fn set_cursor(&mut self, place: Place, select: bool) {
        self.last = Change::Other;
        self.anchor = if select { self.anchor.or(Some(self.cursor)) } else { None };
        self.cursor = self.clamp(place);
        self.show_line(self.cursor.line);
    }

    /// The selection, in order; `None` if nothing is selected.
    pub fn selection(&self) -> Option<(Place, Place)> {
        let anchor = self.clamp(self.anchor?);
        (anchor != self.cursor).then(|| (anchor.min(self.cursor), anchor.max(self.cursor)))
    }

    pub fn left(&mut self, by_word: bool, select: bool) {
        if let (Some((start, _)), false) = (self.selection(), select) {
            return self.set_cursor(start, false);
        }
        self.set_cursor(self.before(self.cursor, by_word), select);
    }

    pub fn right(&mut self, by_word: bool, select: bool) {
        if let (Some((_, end)), false) = (self.selection(), select) {
            return self.set_cursor(end, false);
        }
        self.set_cursor(self.after(self.cursor, by_word), select);
    }

    fn before(&self, place: Place, by_word: bool) -> Place {
        let start = self.kinds[place.line].text.start;
        let text = &self.lines[place.line][start..place.at];
        if text.is_empty() {
            return self.line_before(place.line).map_or(place, |line| self.end_of(line));
        }
        let kept = if by_word {
            let text = text.trim_end();
            match text.chars().next_back() {
                Some(last) => text.trim_end_matches(|c| is_word(c) == is_word(last) && !c.is_whitespace()),
                None => text,
            }
        } else {
            let mut chars = text.chars();
            chars.next_back();
            chars.as_str()
        };
        Place::new(place.line, start + kept.len())
    }

    fn after(&self, place: Place, by_word: bool) -> Place {
        let end = self.kinds[place.line].text.end;
        let text = &self.lines[place.line][place.at..end];
        let Some(first) = text.chars().next() else {
            return self.line_after(place.line).map_or(place, |line| self.start_of(line));
        };
        let rest = if by_word {
            text.trim_start_matches(|c: char| is_word(c) == is_word(first) && !c.is_whitespace()).trim_start()
        } else {
            &text[first.len_utf8()..]
        };
        Place::new(place.line, end - rest.len())
    }

    pub fn home(&mut self, select: bool) {
        self.set_cursor(self.start_of(self.cursor.line), select);
    }

    pub fn end(&mut self, select: bool) {
        self.set_cursor(self.end_of(self.cursor.line), select);
    }

    pub fn top(&mut self, select: bool) {
        self.set_cursor(self.start_of(0), select);
    }

    pub fn bottom(&mut self, select: bool) {
        self.set_cursor(self.end_of(self.last_line()), select);
    }

    pub fn select_all(&mut self) {
        self.anchor = Some(self.start_of(0));
        self.cursor = self.end_of(self.last_line());
        self.last = Change::Other;
    }

    /// The word (or the run of other signs) at `place`.
    pub fn select_word(&mut self, place: Place) {
        let place = self.clamp(place);
        let Range { start, end } = self.kinds[place.line].text.clone();
        let line = &self.lines[place.line];
        let Some(kind) = line[place.at..end].chars().next().or(line[start..place.at].chars().next_back()).map(is_word) else {
            return self.set_cursor(place, false);
        };
        let same = |c: char| is_word(c) == kind && !c.is_whitespace();
        let from = start + line[start..place.at].trim_end_matches(same).len();
        let to = end - line[place.at..end].trim_start_matches(same).len();
        self.set_cursor(Place::new(place.line, from), false);
        self.set_cursor(Place::new(place.line, to), true);
    }

    pub fn select_line(&mut self, line: usize) {
        self.set_cursor(self.start_of(line), false);
        self.set_cursor(self.end_of(line), true);
    }

    /// The text selected, as it's written (with its markup).
    pub fn selected_text(&self) -> Option<String> {
        let (start, end) = self.selection()?;
        if start.line == end.line {
            return Some(self.lines[start.line][start.at..end.at].to_string());
        }
        // A first line that's all selected goes with its markup too.
        let first = if start == self.start_of(start.line) {
            self.lines[start.line].as_str()
        } else {
            &self.lines[start.line][start.at..self.kinds[start.line].text.end]
        };
        let last = if end == self.end_of(end.line) { self.lines[end.line].as_str() } else { &self.lines[end.line][..end.at] };
        let mut text = vec![first];
        text.extend(self.lines[start.line + 1..end.line].iter().map(String::as_str));
        text.push(last);
        Some(text.join("\n"))
    }

    // ----- Typing --------------------------------------------------------------------------

    /// Removes `start..end`; the first line stays what it is.
    fn cut_out(&mut self, start: Place, end: Place) {
        let kept = self.lines[end.line][end.at..self.kinds[end.line].text.end].to_string();
        let first = self.kinds[start.line].text.end;
        self.lines[start.line].replace_range(start.at..first, &kept);
        self.lines.drain(start.line + 1..=end.line);
        self.parse();
        self.anchor = None;
        self.cursor = start;
    }

    fn drop_selection(&mut self) -> bool {
        let Some((start, end)) = self.selection() else { return false };
        self.cut_out(start, end);
        true
    }

    /// Text typed: a char, usually. Some of it makes the line something
    /// else: `[]` and a space a checkbox, `-` a bullet, `#` a heading,
    /// `'''` a verbatim block.
    pub fn type_text(&mut self, typed: &str) {
        let change = if self.selection().is_some() { Change::Other } else { Change::Typing };
        // Undo goes back a word at a time.
        if typed == " " {
            self.last = Change::Other;
        }
        self.begin(change);
        self.drop_selection();
        self.last = Change::Typing;
        let Place { line, at } = self.cursor;
        let text = self.kinds[line].text.clone();
        let before = self.lines[line][text.start..at].to_string();
        let kind = self.kinds[line].kind.clone();
        let becomes = match (typed, &kind, before.as_str()) {
            _ if line == 0 && self.has_title() => None,
            (" ", Kind::Text | Kind::Item(Marker::Bullet), "[]" | "[ ]") => Some("[ ] "),
            (" ", Kind::Text, "-") => Some("* "),
            (" ", Kind::Text | Kind::Item(_), "#") => Some("====="),
            (" ", Kind::Text | Kind::Item(_), "##") => Some("===="),
            (" ", Kind::Text | Kind::Item(_), "###") => Some("==="),
            _ => None,
        };
        if let Some(marker) = becomes {
            let rest = self.lines[line][at..text.end].to_string();
            let space: String = self.lines[line].chars().take_while(|c| matches!(c, ' ' | '\t')).collect();
            let (new, at) = if marker.starts_with('=') {
                (format!("{marker} {rest} {marker}"), marker.len() + 1)
            } else {
                (format!("{space}{marker}{rest}"), space.len() + marker.len())
            };
            self.lines[line] = new;
            return self.finish(Place::new(line, at));
        }
        self.lines[line].insert_str(at, typed);
        let whole = format!("{before}{typed}{}", &self.lines[line][at + typed.len()..text.end + typed.len()]);
        if matches!(kind, Kind::Text | Kind::Item(_)) && matches!(whole.trim(), "'''" | "```") {
            // Opened and closed at once, else all below would be in it.
            self.lines[line] = "'''".into();
            self.lines.splice(line + 1..line + 1, [String::new(), "'''".into()]);
            return self.finish(Place::new(line + 1, 0));
        }
        self.finish(Place::new(line, at + typed.len()));
    }

    pub fn enter(&mut self) {
        // From a new note's title, to the empty line there is.
        if self.cursor == self.end_of(0) && self.has_title() && self.lines.len() == 2 && self.lines[1].is_empty() {
            return self.set_cursor(Place::new(1, 0), false);
        }
        self.begin(Change::Other);
        self.drop_selection();
        let Place { line, at } = self.cursor;
        let Line { kind, indent, text } = self.kinds[line].clone();
        // Enter on an empty item ends the list.
        if matches!(kind, Kind::Item(_)) && text.is_empty() {
            self.lines[line] = if indent > 0 { self.outdented(line) } else { String::new() };
            return self.finish(Place::new(line, usize::MAX));
        }
        let start = match &kind {
            Kind::Item(Marker::Box(_)) => format!("{}[ ] ", "\t".repeat(indent)),
            Kind::Item(Marker::Bullet) => format!("{}* ", "\t".repeat(indent)),
            Kind::Item(Marker::Number(number)) => format!("{}{} ", "\t".repeat(indent), next_number(number)),
            Kind::Code => self.lines[line].chars().take_while(|c| matches!(c, ' ' | '\t')).collect(),
            Kind::Text => self.lines[line][..text.start].to_string(),
            _ => String::new(),
        };
        let rest = self.lines[line][at..text.end].to_string();
        self.lines[line].replace_range(at..text.end, "");
        let place = Place::new(line + 1, start.len());
        self.lines.insert(line + 1, start + &rest);
        self.finish(place);
    }

    pub fn backspace(&mut self, by_word: bool) {
        let selected = self.selection().is_some();
        let Place { line, at } = self.cursor;
        let Line { kind, indent, text } = self.kinds[line].clone();
        self.begin(if selected || by_word { Change::Other } else { Change::Deleting });
        if self.drop_selection() {
            return self.finish(self.cursor);
        }
        if at > text.start {
            let start = self.before(self.cursor, by_word);
            self.cut_out(start, self.cursor);
            return self.finish(start);
        }
        // At its start, a line first stops being an item or a heading.
        let title = line == 0 && self.has_title();
        match kind {
            Kind::Item(_) | Kind::Text if indent > 0 => {
                self.lines[line] = self.outdented(line);
                self.finish(Place::new(line, 0));
            }
            Kind::Item(_) | Kind::Heading(_) if !title => {
                self.lines[line] = self.words_of(line).to_string();
                self.finish(Place::new(line, 0));
            }
            _ if line > 0 => {
                let end = self.end_of(line - 1);
                self.cut_out(end, self.cursor);
                self.finish(end);
            }
            _ => {}
        }
    }

    pub fn delete(&mut self, by_word: bool) {
        let selected = self.selection().is_some();
        self.begin(if selected || by_word { Change::Other } else { Change::Deleting });
        if !self.drop_selection() {
            let start = self.cursor;
            let end = if start == self.end_of(start.line) && start.line + 1 < self.lines.len() {
                self.start_of(start.line + 1)
            } else {
                self.after(start, by_word)
            };
            self.cut_out(start, end);
        }
        self.finish(self.cursor);
    }

    /// Text from the clipboard.
    pub fn paste(&mut self, pasted: &str) {
        let pasted = pasted.replace("\r\n", "\n").replace('\r', "\n");
        if pasted.is_empty() {
            return;
        }
        self.begin(Change::Other);
        self.drop_selection();
        let Place { line, at } = self.cursor;
        let Line { kind, text, .. } = self.kinds[line].clone();
        let title = line == 0 && self.has_title();
        let parts: Vec<&str> = pasted.split('\n').collect();
        let rest = self.lines[line][at..text.end].to_string();
        // Into an empty line, a first line that is something stays it.
        let whole = text.is_empty() && !title && kind != Kind::Code && !matches!(parse_line(parts[0], false).kind, Kind::Text);
        if whole {
            self.lines[line] = parts[0].to_string();
        } else {
            self.lines[line].replace_range(at..text.end, parts[0]);
        }
        let last = line + parts.len() - 1;
        self.lines.splice(line + 1..line + 1, parts[1..].iter().map(|part| part.to_string()));
        if parts.len() == 1 {
            let end = if whole { self.lines[line].len() } else { at + parts[0].len() };
            self.lines[line].insert_str(end, &rest);
            return self.finish(Place::new(line, end));
        }
        let end = self.lines[last].len();
        self.lines[last].push_str(&rest);
        self.finish(Place::new(last, end));
    }

    /// Puts `text` in a line of its own, after the cursor's.
    pub fn insert_line(&mut self, text: &str) {
        self.begin(Change::Other);
        let line = self.cursor.line;
        if self.words_of(line).is_empty() && self.kinds[line].kind == Kind::Text {
            self.lines[line] = text.to_string();
        } else {
            self.lines.insert(line + 1, text.to_string());
        }
        let next = if self.lines[line] == text { line + 1 } else { line + 2 };
        if next == self.lines.len() {
            self.lines.push(String::new());
        }
        self.finish(Place::new(next, 0));
    }

    /// Ctrl+B, Ctrl+I: `mark` around the selection (or the word), or away.
    pub fn surround(&mut self, mark: &str) {
        if self.selection().is_none() {
            self.select_word(self.cursor);
        }
        let Some((start, end)) = self.selection().filter(|(start, end)| start.line == end.line) else { return };
        self.begin(Change::Other);
        let line = &mut self.lines[start.line];
        let (from, to) = if line[..start.at].ends_with(mark) && line[end.at..].starts_with(mark) {
            line.replace_range(end.at..end.at + mark.len(), "");
            line.replace_range(start.at - mark.len()..start.at, "");
            (start.at - mark.len(), end.at - mark.len())
        } else {
            line.insert_str(end.at, mark);
            line.insert_str(start.at, mark);
            (start.at + mark.len(), end.at + mark.len())
        };
        self.finish(Place::new(start.line, to));
        self.anchor = Some(Place::new(start.line, from));
    }

    /// Tab, Shift+Tab: the lines selected (or the cursor's) deeper, or less.
    pub fn indent(&mut self, deeper: bool) {
        let (first, last) = self.selection().map_or((self.cursor.line, self.cursor.line), |(start, end)| (start.line, end.line));
        // In text, Tab is one.
        if deeper && first == last && !matches!(self.kinds[first].kind, Kind::Item(_)) {
            return self.type_text("\t");
        }
        self.begin(Change::Other);
        let (cursor, anchor) = (self.cursor, self.anchor);
        let mut moved = vec![0isize; self.lines.len()];
        for line in first..=last {
            let before = self.lines[line].len() as isize;
            if deeper {
                self.lines[line].insert(0, '\t');
            } else {
                self.lines[line] = self.outdented(line);
            }
            moved[line] = self.lines[line].len() as isize - before;
        }
        let shift = |place: Place| Place::new(place.line, (place.at as isize + moved[place.line]).max(0) as usize);
        self.finish(shift(cursor));
        self.anchor = anchor.map(shift);
    }

    /// Line `line`, one step less indented.
    fn outdented(&self, line: usize) -> String {
        let line = &self.lines[line];
        line.strip_prefix('\t').or_else(|| line.strip_prefix("  ")).unwrap_or(line).to_string()
    }

    /// Alt+Up / Alt+Down: the line, with what's under it, past the next one.
    pub fn move_line(&mut self, up: bool) {
        let line = self.cursor.line;
        let first = usize::from(self.has_title());
        let end = self.item_end(line);
        if line < first || (up && line == first) || (!up && end == self.lines.len()) {
            return;
        }
        self.begin(Change::Other);
        let to = if up {
            // Past the whole item above.
            let mut to = line - 1;
            while to > first && self.kinds[to].indent > self.kinds[line].indent && self.kinds[to - 1].kind != Kind::Text {
                to -= 1;
            }
            to
        } else {
            self.item_end(end)
        };
        let at = self.cursor.at;
        let start = self.move_block(line..end, to);
        self.finish(Place::new(start, at));
    }

    /// Moves `block` to before line `to`; returns where it starts now.
    fn move_block(&mut self, block: Range<usize>, to: usize) -> usize {
        let length = block.len();
        let to = if to > block.start { to - length } else { to };
        let moved: Vec<String> = self.lines.drain(block).collect();
        self.lines.splice(to..to, moved);
        to
    }

    /// The line after item `line` and the ones under it (deeper).
    fn item_end(&self, line: usize) -> usize {
        let indent = self.kinds[line].indent;
        if !matches!(self.kinds[line].kind, Kind::Item(_)) {
            return line + 1;
        }
        (line + 1..self.lines.len())
            .find(|&next| self.kinds[next].indent <= indent)
            .unwrap_or(self.lines.len())
    }

    // ----- Checkboxes ---------------------------------------------------------------------------

    /// Ctrl+Enter: ticks the cursor's box; a line without one gets it.
    pub fn toggle_box(&mut self) {
        let line = self.cursor.line;
        if self.kinds[line].is_box() {
            return self.tick(line);
        }
        if (line == 0 && self.has_title()) || !matches!(self.kinds[line].kind, Kind::Text | Kind::Item(_)) {
            return;
        }
        self.begin(Change::Other);
        let from_end = self.kinds[line].text.end - self.cursor.at;
        self.lines[line] = format!("{}[ ] {}", "\t".repeat(self.kinds[line].indent), self.words_of(line));
        self.finish(Place::new(line, self.lines[line].len() - from_end));
    }

    /// Ticks the box of line `line`, or unticks it.
    pub fn tick(&mut self, line: usize) {
        let Kind::Item(Marker::Box(check)) = self.kinds[line].kind else { return };
        self.begin(Change::Other);
        let done = check == Check::Open;
        let at = self.kinds[line].text.start - "[ ] ".len();
        self.lines[line].replace_range(at..at + 3, if done { "[*]" } else { "[ ]" });
        let cursor = self.cursor;
        let section = self.done_section();
        // Only whole items move, not the ones under another.
        if self.kinds[line].indent > 0 || (section.is_none() && self.title() != Some(TODO)) {
            return self.finish(cursor);
        }
        let inside = section.as_ref().is_some_and(|section| section.contains(&line));
        if done == inside {
            return self.finish(cursor);
        }
        let block = line..self.item_end(line);
        let to = match (done, section) {
            (true, Some(section)) => section.start + 1,
            (true, None) => {
                while self.lines.len() > block.end && self.lines.last().is_some_and(|line| line.trim().is_empty()) {
                    self.lines.pop();
                }
                self.lines.extend([String::new(), format!("===== {DONE} =====")]);
                self.lines.len()
            }
            (false, _) => self.list_end(),
        };
        let from = block.clone();
        let start = self.move_block(block, to);
        // The cursor stays with its text, but doesn't follow the box ticked.
        let line = if from.contains(&cursor.line) {
            from.start
        } else {
            let without = if cursor.line >= from.end { cursor.line - from.len() } else { cursor.line };
            if without >= start { without + from.len() } else { without }
        };
        let folded = self.folded;
        self.finish(Place::new(line, cursor.at));
        if folded {
            self.fold_done(true);
        }
    }

    /// Where a new item goes: after the last box above the first heading
    /// (else under the title).
    fn list_end(&self) -> usize {
        let first = usize::from(self.has_title());
        let end = (first..self.lines.len())
            .find(|&line| matches!(self.kinds[line].kind, Kind::Heading(_)))
            .unwrap_or(self.lines.len());
        (first..end)
            .rev()
            .find(|&line| self.kinds[line].is_box() && self.kinds[line].indent == 0)
            .map_or(first, |line| self.item_end(line))
    }

    /// Adds things to do, after the ones there.
    pub fn add_boxes(&mut self, boxes: &[(bool, String)]) {
        self.begin(Change::Other);
        let before = self.lines.len();
        for (done, text) in boxes {
            let at = self.list_end();
            // The lines after the first are under it.
            let mut parts = text.trim_end().split('\n');
            let mut new = vec![format!("[ ] {}", parts.next().unwrap_or_default().trim())];
            new.extend(parts.filter(|part| !part.trim().is_empty()).map(|part| format!("\t{}", part.trim())));
            let count = new.len();
            self.lines.splice(at..at, new);
            if at <= self.cursor.line {
                self.cursor.line += count;
            }
            self.parse();
            if *done {
                self.tick(at);
            }
        }
        if self.lines.len() == before {
            return;
        }
        self.finish(self.cursor);
    }

    /// Adds `text` at the end, on lines of its own (above "Done", if that's
    /// the last thing).
    pub fn add_text(&mut self, text: &str) {
        self.begin(Change::Other);
        let mut at = self.done_section().filter(|done| done.end == self.lines.len()).map_or(self.lines.len(), |done| done.start);
        let below = at < self.lines.len();
        while at > 1 && self.lines[at - 1].trim().is_empty() {
            at -= 1;
            self.lines.remove(at);
        }
        let mut new = vec![String::new()];
        new.extend(text.trim_matches('\n').split('\n').map(str::to_string));
        if below {
            new.push(String::new());
        }
        self.lines.splice(at..at, new);
        self.final_newline = true;
        self.finish(self.cursor);
    }

    /// The "Done" heading and the lines under it.
    pub fn done_section(&self) -> Option<Range<usize>> {
        let level = |line: usize| match self.kinds[line].kind {
            Kind::Heading(level) => Some(level),
            _ => None,
        };
        let start = (1..self.lines.len())
            .find(|&line| level(line).is_some() && self.words_of(line).trim().eq_ignore_ascii_case(DONE))?;
        let end = (start + 1..self.lines.len())
            .find(|&line| level(line).is_some_and(|other| Some(other) <= level(start)))
            .unwrap_or(self.lines.len());
        Some(start..end)
    }

    /// How many boxes are under "Done".
    pub fn done_count(&self) -> usize {
        self.done_section().map_or(0, |section| section.filter(|&line| self.kinds[line].is_box()).count())
    }

    pub fn is_folded(&self) -> bool {
        self.folded && self.done_section().is_some()
    }

    pub fn fold_done(&mut self, folded: bool) {
        self.folded = folded;
        if let Some(section) = self.done_section().filter(|section| folded && section.contains(&self.cursor.line)) {
            self.anchor = None;
            self.cursor = self.end_of(section.start);
        }
    }

    /// The lines that aren't shown.
    pub fn hidden(&self) -> Range<usize> {
        match self.done_section() {
            Some(section) if self.folded => section.start + 1..section.end,
            _ => 0..0,
        }
    }

    /// Unfolds "Done" if line `line` is in it.
    fn show_line(&mut self, line: usize) {
        if self.hidden().contains(&line) {
            self.folded = false;
        }
    }

    fn line_before(&self, line: usize) -> Option<usize> {
        let hidden = self.hidden();
        let before = line.checked_sub(1)?;
        Some(if hidden.contains(&before) { hidden.start - 1 } else { before })
    }

    fn line_after(&self, line: usize) -> Option<usize> {
        let hidden = self.hidden();
        let after = if hidden.contains(&(line + 1)) { hidden.end } else { line + 1 };
        (after < self.lines.len()).then_some(after)
    }

    fn last_line(&self) -> usize {
        self.line_before(self.lines.len()).unwrap_or(0)
    }

    /// The first place with one of `words` (any case).
    pub fn find(&self, words: &[String]) -> Option<Place> {
        (0..self.lines.len()).find_map(|line| {
            let start = self.kinds[line].text.start;
            words
                .iter()
                .filter_map(|word| zim_markup::find_word(self.words_of(line), word).first().map(|found| found.start))
                .min()
                .map(|at| Place::new(line, start + at))
        })
    }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// `1.` → `2.`, `a.` → `b.`.
fn next_number(number: &str) -> String {
    let number = number.trim_end_matches('.');
    match number.parse::<u64>() {
        Ok(value) => format!("{}.", value + 1),
        Err(_) => {
            let letter = number.bytes().next().unwrap_or(b'a');
            format!("{}.", if matches!(letter, b'z' | b'Z') { letter } else { letter + 1 } as char)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEADER: &str = "Content-Type: text/x-zim-wiki\nWiki-Format: zim 0.6\n\n";

    /// The page with `body`, the cursor where `|` is.
    fn page(body: &str) -> PageText {
        let (line, at) = body.split('\n').enumerate().find_map(|(line, text)| text.find('|').map(|at| (line, at))).expect("a cursor");
        let mut page = PageText::new(&body.replacen('|', "", 1));
        page.set_cursor(Place::new(line, at), false);
        page
    }

    /// The page's text, with `|` at the cursor.
    fn shown(page: &PageText) -> String {
        let mut lines = page.lines.clone();
        lines[page.cursor.line].insert(page.cursor.at, '|');
        lines.join("\n")
    }

    fn typed(page: &mut PageText, text: &str) {
        text.chars().for_each(|c| if c == '\n' { page.enter() } else { page.type_text(&c.to_string()) });
    }

    #[test]
    fn a_file_is_kept_as_it_is() {
        for body in ["====== A ======\nCreated today\n\ntext\n", "no title, no end", "", "a\n\n\n", "x\r\ny\r\n"] {
            let text = format!("{HEADER}{body}");
            let text = if body.contains('\r') { text.replace("\r\n", "\n").replace('\n', "\r\n") } else { text };
            assert_eq!(PageText::new(&text).text(), text);
            assert_eq!(PageText::new(body).text(), body);
        }
        assert_eq!(PageText::new("a\r\nb\nc").text(), "a\r\nb\nc");
        let page = PageText::new(&format!("{HEADER}====== My title ======\n"));
        assert_eq!(page.title(), Some("My title"));
        assert_eq!((page.line_of_file(3), page.line_of_file(99)), (0, 0));
    }

    #[test]
    fn a_new_note_is_typed_from_its_title() {
        let mut page = page("====== | ======");
        typed(&mut page, "- Plans\nfirst\n[] one\ntwo\n# Later\n- a\nb");
        assert_eq!(shown(&page), "====== - Plans ======\nfirst\n[ ] one\n[ ] two\n===== Later =====\n* a\n* b|");
    }

    #[test]
    fn a_note_without_a_title_gets_its_first_words() {
        let mut page = page("======  ======\n\n|");
        assert!(!page.title_from_words());
        typed(&mut page, "[] call **Ann** about the new board today");
        assert!(page.title_from_words());
        assert_eq!(page.title(), Some("call Ann about the new board"));
        assert!(shown(&page).ends_with("today|"));
        // Enter in a new note's title goes to the line there is.
        let mut page = self::page("====== T| ======\n\n");
        page.enter();
        assert_eq!(shown(&page), "====== T ======\n|");
    }

    #[test]
    fn a_change_from_elsewhere_can_be_undone() {
        let mut page = page("====== To do ======\n[ ] a|\n\n===== Done =====\n[*] b");
        page.set_text("====== To do ======\n[ ] a\n[ ] c\n\n===== Done =====\n[*] b\n");
        assert!(page.is_folded() && page.cursor() == Place::new(1, 5));
        assert!(page.text().ends_with("[*] b\n"));
        page.undo();
        assert_eq!(page.line_count(), 5);
    }

    #[test]
    fn enter_goes_on_with_lists_and_ends_them() {
        let mut page = page("1. one|");
        typed(&mut page, "\nx");
        assert_eq!(shown(&page), "1. one\n2. x|");
        let mut page = self::page("[*] a|b");
        page.enter();
        assert_eq!(shown(&page), "[*] a\n[ ] |b");
        let mut page = self::page("\t* |");
        page.enter();
        assert_eq!(shown(&page), "* |");
        page.enter();
        assert_eq!(shown(&page), "|");
        // In a heading, what's after the cursor is text.
        let mut page = self::page("== a|b ==");
        page.enter();
        assert_eq!(shown(&page), "== a ==\n|b");
    }

    #[test]
    fn backspace_at_a_lines_start() {
        let mut page = page("== a ==\n\t[ ] |b");
        page.backspace(false);
        assert_eq!(shown(&page), "== a ==\n[ ] |b");
        page.backspace(false);
        assert_eq!(shown(&page), "== a ==\n|b");
        page.backspace(false);
        assert_eq!(shown(&page), "== a|b ==");
        // The title stays one.
        let mut page = self::page("====== |T ======\nx");
        page.backspace(false);
        assert_eq!(shown(&page), "====== |T ======\nx");
        page.end(false);
        page.delete(false);
        assert_eq!(shown(&page), "====== T|x ======");
    }

    #[test]
    fn verbatim_blocks_are_closed_when_opened() {
        let mut page = page("|\nafter");
        typed(&mut page, "'''* x\n  y\nz");
        assert_eq!(shown(&page), "'''\n* x\n  y\n  z|\n'''\nafter");
        assert_eq!(page.kinds[1].kind, Kind::Code);
        assert_eq!(page.kinds[5].kind, Kind::Text);
    }

    #[test]
    fn the_cursor_skips_the_markup() {
        let mut page = page("a\n[ ] |b\n== c ==");
        page.left(false, false);
        assert_eq!(shown(&page), "a|\n[ ] b\n== c ==");
        page.right(false, false);
        page.right(false, false);
        page.right(false, false);
        assert_eq!(shown(&page), "a\n[ ] b\n== |c ==");
        let mut page = self::page("one, two|");
        page.left(true, false);
        assert_eq!(shown(&page), "one, |two");
        page.left(true, false);
        assert_eq!(shown(&page), "one|, two");
        page.backspace(true);
        assert_eq!(shown(&page), "|, two");
    }

    #[test]
    fn selecting_copying_and_pasting() {
        let mut page = page("[ ] |one\n[ ] two\n[ ] three");
        page.set_cursor(Place::new(1, 7), true);
        let copied = page.selected_text().unwrap();
        assert_eq!(copied, "[ ] one\n[ ] two");
        page.delete(false);
        assert_eq!(shown(&page), "[ ] |\n[ ] three");
        page.paste(&copied);
        assert_eq!(shown(&page), "[ ] one\n[ ] two|\n[ ] three");
        page.undo();
        page.undo();
        assert_eq!(page.lines, ["[ ] one", "[ ] two", "[ ] three"]);
        page.redo();
        assert_eq!(page.lines, ["[ ] ", "[ ] three"]);
        let mut page = self::page("ab|cd");
        page.paste("1\n2");
        assert_eq!(shown(&page), "ab1\n2|cd");
        page.select_all();
        page.type_text("è");
        assert_eq!(shown(&page), "è|");
        page.backspace(false);
        assert_eq!(shown(&page), "|");
    }

    #[test]
    fn typing_is_undone_word_by_word() {
        let mut page = page("|");
        typed(&mut page, "one two");
        page.undo();
        assert_eq!(shown(&page), "one|");
        page.undo();
        assert_eq!(shown(&page), "|");
    }

    #[test]
    fn bold_on_and_off() {
        let mut page = page("a wo|rd");
        page.surround("**");
        assert_eq!(page.lines, ["a **word**"]);
        page.surround("**");
        assert_eq!(page.lines, ["a word"]);
    }

    #[test]
    fn items_move_and_indent_with_what_is_under_them() {
        let mut page = page("====== T ======\n[ ] a\n\t[ ] a1\n[ ] |b");
        page.move_line(true);
        assert_eq!(shown(&page), "====== T ======\n[ ] |b\n[ ] a\n\t[ ] a1");
        page.move_line(true);
        assert_eq!(page.cursor.line, 1);
        page.move_line(false);
        assert_eq!(shown(&page), "====== T ======\n[ ] a\n\t[ ] a1\n[ ] |b");
        page.indent(true);
        assert_eq!(shown(&page), "====== T ======\n[ ] a\n\t[ ] a1\n\t[ ] |b");
        page.indent(false);
        assert_eq!(page.lines[3], "[ ] b");
    }

    #[test]
    fn boxes_ticked_go_under_done() {
        let mut page = page("====== To do ======\n[ ] a|\n\tmore\n[ ] b\n\n== Later ==\n[ ] c\n");
        page.toggle_box();
        assert_eq!(
            page.lines,
            ["====== To do ======", "[ ] b", "", "== Later ==", "[ ] c", "", "===== Done =====", "[*] a", "\tmore"]
        );
        // Folded: the cursor goes to what's next, and never into it.
        assert_eq!((page.cursor.line, page.is_folded(), page.hidden()), (1, true, 7..9));
        page.bottom(false);
        assert_eq!(page.cursor.line, 6);
        page.right(false, false);
        assert_eq!(page.cursor.line, 6);
        page.tick(4);
        assert_eq!(page.lines[6..], ["[*] c", "[*] a", "\tmore"]);
        assert_eq!(page.done_count(), 2);
        // Unticked, it's back at the end of the first list.
        page.fold_done(false);
        page.tick(7);
        assert_eq!(page.lines[1..4], ["[ ] b", "[ ] a", "\tmore"]);
        page.undo();
        assert_eq!(page.lines[1], "[ ] b");
        assert_eq!(page.lines[2], "");
    }

    #[test]
    fn in_other_notes_boxes_stay() {
        let mut page = page("====== Trip ======\n[ ] a|\n[ ] b");
        page.toggle_box();
        assert_eq!(shown(&page), "====== Trip ======\n[*] a|\n[ ] b");
        page.toggle_box();
        assert_eq!(page.lines[1], "[ ] a");
        // A line without a box gets one.
        let mut page = self::page("* te|xt");
        page.toggle_box();
        assert_eq!(shown(&page), "[ ] te|xt");
    }

    #[test]
    fn things_to_do_are_added_after_the_ones_there() {
        let mut page = page("====== To do ======\n[ ] a\n== Later ==\n[ ] c|");
        page.add_boxes(&[(false, "b\nwith this".into()), (true, "old".into())]);
        assert_eq!(
            page.lines,
            ["====== To do ======", "[ ] a", "[ ] b", "\twith this", "== Later ==", "[ ] c", "", "===== Done =====", "[*] old"]
        );
        assert_eq!(page.lines[page.cursor.line], "[ ] c");
        let mut empty = PageText::new("====== To do ======\n\n");
        empty.add_boxes(&[(false, "x".into())]);
        assert_eq!(empty.text(), "====== To do ======\n[ ] x\n\n");
    }

    #[test]
    fn text_is_added_at_the_end() {
        let mut page = PageText::new("====== A ======\n\n");
        page.add_text("\none\ntwo\n");
        assert_eq!(page.text(), "====== A ======\n\none\ntwo\n");
        let mut page = PageText::new("====== A ======\nx\n\n===== Done =====\n[*] b\n");
        page.add_text("new");
        assert_eq!(page.text(), "====== A ======\nx\n\nnew\n\n===== Done =====\n[*] b\n");
    }

    #[test]
    fn words_are_found() {
        let page = page("====== A ======\nthe **USB** port|");
        assert_eq!(page.find(&["usb".into()]), Some(Place::new(1, 6)));
        assert_eq!(page.find(&["zzz".into()]), None);
    }
}
