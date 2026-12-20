//! Editing commands shared by both keymaps, and used by shortcuts and the
//! right-click menu: copy / cut, select all, comment lines, move / copy /
//! delete / indent lines, find, go to line, and the mouse.
//!
//! "The lines" a command works on are those of the selection (VS Code
//! selection or Vim Visual mode), or else the cursor's line.

use super::{CommandKind, Editor, Keymap, Mode};
use crate::line_edit::LineEdit;
use crate::motion::Position;

impl Editor {
    // ----- Clipboard --------------------------------------------------------------

    /// Copy: the selected text. With nothing selected, VS Code copies the
    /// whole line (Vim copies nothing). The text is returned for the
    /// clipboard.
    pub fn copy_selection(&mut self) -> Option<String> {
        match self.keymap {
            Keymap::VsCode => match self.selection_range() {
                Some(range) => Some(self.buffer.slice(range.start, range.end)),
                None => Some(self.whole_line_text(self.cursor.line)),
            },
            Keymap::Vim => {
                if !matches!(self.mode, Mode::Visual | Mode::VisualLine) {
                    return None;
                }
                self.apply_to_selection(super::Operator::Yank);
                Some(self.register.text.clone())
            }
        }
    }

    /// The selected text, changing nothing (unlike [`Self::copy_selection`],
    /// which in Vim mode leaves Visual mode and fills the register).
    pub fn selected_text(&self) -> Option<String> {
        if self.keymap == Keymap::VsCode {
            return self.selection_range().map(|range| self.buffer.slice(range.start, range.end));
        }
        let selection = self.selection()?;
        let (start, end) = if selection.linewise {
            (self.buffer.line_start(selection.start.line), self.buffer.line_start(selection.end.line + 1))
        } else {
            (selection.start.to_index(&self.buffer), selection.end.to_index(&self.buffer) + 1)
        };
        Some(self.buffer.slice(start, end)).filter(|text| !text.is_empty())
    }

    /// Cut: like [`Self::copy_selection`], then deletes what was copied.
    pub fn cut_selection(&mut self) -> Option<String> {
        match self.keymap {
            Keymap::VsCode => {
                if self.selection_range().is_some() {
                    let text = self.copy_selection();
                    self.checkpoint();
                    self.last_edit = None;
                    self.delete_selection();
                    text
                } else {
                    let text = self.whole_line_text(self.cursor.line);
                    self.delete_lines();
                    Some(text)
                }
            }
            Keymap::Vim => {
                if !matches!(self.mode, Mode::Visual | Mode::VisualLine) {
                    return None;
                }
                self.apply_to_selection(super::Operator::Delete);
                Some(self.register.text.clone())
            }
        }
    }

    /// Line `line` with a line break, as copied when nothing is selected.
    fn whole_line_text(&self, line: usize) -> String {
        format!("{}\n", self.buffer.line(line))
    }

    /// Selects the whole text (Vim: in Visual mode).
    pub fn select_all(&mut self) {
        let start = Position::new(0, 0);
        match self.keymap {
            Keymap::VsCode => {
                self.selection_anchor = Some(start);
                self.cursor = Position::from_index(self.buffer.len_chars(), &self.buffer);
            }
            Keymap::Vim => {
                self.reset_pending();
                self.anchor = start;
                self.mode = Mode::Visual;
                let last = self.buffer.line_count().saturating_sub(1);
                self.cursor = Position::new(last, self.buffer.line_len(last));
                self.clamp_cursor();
            }
        }
    }

    // ----- Line commands ----------------------------------------------------------

    /// The first and last line the line commands act on.
    pub(super) fn selected_lines(&self) -> (usize, usize) {
        match self.selection() {
            Some(selection) => {
                let mut last = selection.end.line;
                // A VS Code selection ending at the very start of a line
                // (e.g. after Shift+Down) doesn't include that line.
                if let Some(range) = self.selection_range() {
                    let end = Position::from_index(range.end, &self.buffer);
                    if end.column == 0 && end.line > selection.start.line {
                        last = end.line - 1;
                    }
                }
                (selection.start.line, last.max(selection.start.line))
            }
            None => (self.cursor.line, self.cursor.line),
        }
    }

    /// The line break the file uses ("\r\n" or "\n").
    fn line_ending(&self) -> &'static str {
        let first = self.buffer.line_start(1);
        if first >= 2 && self.buffer.char_at(first - 2) == Some('\r') {
            "\r\n"
        } else {
            "\n"
        }
    }

    /// Replaces lines `first..=last` (without their final line break) with
    /// `lines`.
    fn replace_lines(&mut self, first: usize, last: usize, lines: &[String]) {
        let start = self.buffer.line_start(first);
        let end = self.buffer.line_start(last) + self.buffer.line_len(last);
        self.buffer.remove(start, end);
        self.buffer.insert(start, &lines.join(self.line_ending()));
    }

    /// Puts `lines` where buffer lines `start..start + count` are (count 0:
    /// inserts them above line `start`; no `lines`: deletes the lines), as
    /// one undo step; the cursor goes to the first line. For "revert this
    /// change" from the gutter.
    pub fn restore_lines(&mut self, start: usize, count: usize, lines: &[String]) {
        let line_count = self.buffer.line_count();
        if start > line_count || (count > 0 && start + count > line_count) {
            return;
        }
        self.checkpoint();
        self.last_edit = None;
        let eol = self.line_ending();
        match (count, lines.is_empty()) {
            (0, true) => {}
            (0, false) => {
                let text: String = lines.iter().map(|line| format!("{line}{eol}")).collect();
                if start >= line_count {
                    // After the last line (which has no line break).
                    let end = self.buffer.len_chars();
                    let text = format!("{eol}{}", lines.join(eol));
                    self.buffer.insert(end, &text);
                } else {
                    self.buffer.insert(self.buffer.line_start(start), &text);
                }
            }
            (_, false) => self.replace_lines(start, start + count - 1, lines),
            (_, true) => {
                let from = self.buffer.line_start(start);
                if start + count < line_count {
                    let to = self.buffer.line_start(start + count);
                    self.buffer.remove(from, to);
                } else if start > 0 {
                    // The last lines: take the line break before them.
                    let end = self.buffer.len_chars();
                    let before = self.buffer.line_start(start - 1) + self.buffer.line_len(start - 1);
                    self.buffer.remove(before, end);
                } else {
                    let end = self.buffer.len_chars();
                    self.buffer.remove(from, end);
                }
            }
        }
        self.selection_anchor = None;
        self.cursor = Position::new(start.min(self.buffer.line_count().saturating_sub(1)), 0);
        self.clamp_cursor();
    }

    /// Moves the cursor and the selection's other end down by `delta`
    /// lines (up if negative), after lines were moved.
    fn shift_lines(&mut self, delta: isize) {
        let shift = |position: &mut Position| {
            position.line = position.line.saturating_add_signed(delta);
        };
        shift(&mut self.cursor);
        shift(&mut self.anchor);
        if let Some(anchor) = &mut self.selection_anchor {
            shift(anchor);
        }
    }

    /// Alt+Up / Alt+Down: moves the lines one up or down.
    pub fn move_lines(&mut self, up: bool) {
        let (first, last) = self.selected_lines();
        let last_line = self.buffer.line_count().saturating_sub(1);
        if (up && first == 0) || (!up && last >= last_line) {
            return;
        }
        self.checkpoint();
        self.last_edit = None;
        let block: Vec<String> = (first..=last).map(|line| self.buffer.line(line)).collect();
        if up {
            let mut lines = block;
            lines.push(self.buffer.line(first - 1));
            self.replace_lines(first - 1, last, &lines);
            self.shift_lines(-1);
        } else {
            let mut lines = vec![self.buffer.line(last + 1)];
            lines.extend(block);
            self.replace_lines(first, last + 1, &lines);
            self.shift_lines(1);
        }
        self.clamp_cursor();
    }

    /// Shift+Alt+Up / Down: copies the lines above or below; the cursor
    /// goes with the copy below, as in VS Code.
    pub fn duplicate_lines(&mut self, up: bool) {
        let (first, last) = self.selected_lines();
        self.checkpoint();
        self.last_edit = None;
        let block: Vec<String> = (first..=last).map(|line| self.buffer.line(line)).collect();
        let doubled: Vec<String> = block.iter().chain(block.iter()).cloned().collect();
        self.replace_lines(first, last, &doubled);
        if !up {
            self.shift_lines((last - first + 1) as isize);
        }
        self.clamp_cursor();
    }

    /// Ctrl+Shift+K: deletes the lines (without copying them).
    pub fn delete_lines(&mut self) {
        let (first, last) = self.selected_lines();
        self.checkpoint();
        self.last_edit = None;
        self.selection_anchor = None;
        let start = self.buffer.line_start(first);
        let end = self.buffer.line_start(last + 1);
        // The last lines take the line break before them along.
        let (start, end) = if last + 1 >= self.buffer.line_count() && first > 0 {
            (
                self.buffer.line_start(first - 1) + self.buffer.line_len(first - 1),
                self.buffer.len_chars(),
            )
        } else {
            (start, end)
        };
        self.buffer.remove(start, end);
        let line = first.min(self.buffer.line_count().saturating_sub(1));
        self.cursor = Position::new(line, self.desired_column);
        if self.keymap == Keymap::Vim {
            self.mode = Mode::Normal;
        }
        self.clamp_cursor();
    }

    /// Tab / Shift+Tab on lines: adds or removes one level of indentation.
    pub fn indent_lines(&mut self, outdent: bool) {
        let (first, last) = self.selected_lines();
        self.checkpoint();
        self.last_edit = None;
        let unit = self.indent_unit.clone();
        let lines: Vec<String> = (first..=last)
            .map(|line| {
                let text = self.buffer.line(line);
                if outdent {
                    // One tab, or up to one unit's worth of spaces.
                    if let Some(rest) = text.strip_prefix('\t') {
                        return rest.to_string();
                    }
                    let spaces = text
                        .chars()
                        .take(unit.chars().count().max(1))
                        .take_while(|ch| *ch == ' ')
                        .count();
                    text[spaces..].to_string()
                } else if text.is_empty() {
                    text // No trailing spaces on blank lines.
                } else {
                    format!("{unit}{text}")
                }
            })
            .collect();
        let cursor_line_before = self.buffer.line_len(self.cursor.line);
        self.replace_lines(first, last, &lines);
        // Keep the cursor on the same char.
        let change = self.buffer.line_len(self.cursor.line) as isize - cursor_line_before as isize;
        self.cursor.column = self.cursor.column.saturating_add_signed(change);
        self.clamp_cursor();
    }

    /// Ctrl+/: comments the lines out with `prefix` (e.g. "//"), or, if
    /// they all are, uncomments them.
    pub fn toggle_comment(&mut self, prefix: &str) {
        let (first, last) = self.selected_lines();
        let lines: Vec<String> = (first..=last).map(|line| self.buffer.line(line)).collect();
        let is_blank = |line: &String| line.trim().is_empty();
        let all_commented = lines
            .iter()
            .filter(|line| !is_blank(line))
            .all(|line| line.trim_start().starts_with(prefix));
        // Comments go at the smallest indentation, so they line up.
        let indent = lines
            .iter()
            .filter(|line| !is_blank(line))
            .map(|line| line.len() - line.trim_start().len())
            .min()
            .unwrap_or(0);
        let changed: Vec<String> = lines
            .iter()
            .map(|line| {
                if is_blank(line) {
                    line.clone()
                } else if all_commented {
                    let start = line.len() - line.trim_start().len();
                    let rest = &line[start + prefix.len()..];
                    let rest = rest.strip_prefix(' ').unwrap_or(rest);
                    format!("{}{rest}", &line[..start])
                } else {
                    format!("{}{prefix} {}", &line[..indent], &line[indent..])
                }
            })
            .collect();
        self.checkpoint();
        self.last_edit = None;
        let before = self.buffer.line_len(self.cursor.line);
        self.replace_lines(first, last, &changed);
        let change = self.buffer.line_len(self.cursor.line) as isize - before as isize;
        self.cursor.column = self.cursor.column.saturating_add_signed(change);
        self.selection_anchor = None;
        self.clamp_cursor();
    }

    /// Ctrl+L: selects the cursor's line; again, the next one too.
    pub fn select_line(&mut self) {
        if self.keymap == Keymap::Vim {
            self.enter_visual(Mode::VisualLine);
            return;
        }
        let (first, last) = match self.selection_range() {
            Some(_) => self.selected_lines(),
            None => (self.cursor.line, self.cursor.line),
        };
        let next = last + 1;
        self.selection_anchor = Some(Position::new(first, 0));
        self.cursor = if next < self.buffer.line_count() {
            Position::new(next, 0)
        } else {
            Position::new(last, self.buffer.line_len(last))
        };
    }

    // ----- Find and go to line ------------------------------------------------------

    /// Ctrl+F: starts typing a search on the status line (prefilled with
    /// the selection, if it's on one line). Enter jumps to the match.
    pub fn start_find(&mut self) {
        // With text selected, that's what is looked for: it's typed in the
        // find line (Enter: the next one) and is the search for F3 / n.
        let selected = self.selected_search_text();
        if let Some(text) = &selected {
            self.last_search = Some(text.clone());
        }
        self.reset_pending();
        if self.keymap == Keymap::Vim {
            self.mode = Mode::Normal;
        }
        self.command_line = LineEdit::new(selected.unwrap_or_default());
        self.mode = Mode::CommandLine(CommandKind::Search);
    }

    /// The selected text, if it's on one line (and not whole lines): what
    /// Ctrl+F or a project search looks for. Works in both keymaps.
    pub fn selected_search_text(&self) -> Option<String> {
        let selection = self.selection()?;
        if selection.linewise || selection.start.line != selection.end.line {
            return None;
        }
        let start = selection.start.to_index(&self.buffer);
        // `end` is inclusive.
        let end = (selection.end.to_index(&self.buffer) + 1).min(self.buffer.len_chars());
        let text = self.buffer.slice(start, end);
        let text = text.trim_end_matches(['\n', '\r']);
        (!text.trim().is_empty()).then(|| text.to_string())
    }

    /// Ctrl+G: starts typing a line number on the status line.
    pub fn start_go_to_line(&mut self) {
        self.reset_pending();
        self.command_line = LineEdit::default();
        self.mode = Mode::CommandLine(CommandKind::Command);
    }

    /// F3 / Shift+F3: the next (previous) match of the last search. VS
    /// Code mode selects it; Vim moves the cursor onto it.
    pub fn find_next(&mut self, forward: bool) {
        let Some(needle) = self.last_search.clone() else {
            self.message = Some("Nothing to find yet (Ctrl+F)".into());
            return;
        };
        if self.keymap == Keymap::Vim {
            self.run_motion(if forward {
                super::Motion::SearchNext
            } else {
                super::Motion::SearchPrevious
            });
            return;
        }
        // Search after the selection going forward, before it going back.
        let (start, end) = match self.selection_range() {
            Some(range) => (range.start, range.end),
            None => {
                let index = self.cursor.to_index(&self.buffer);
                (index, index)
            }
        };
        // `find` looks strictly after its index going forward.
        let from = if forward {
            end.saturating_sub(1)
        } else {
            start
        };
        let found = if forward && end == 0 && self.buffer.to_text().starts_with(&needle) {
            Some(0)
        } else {
            self.find(&needle, from, forward)
        };
        match found {
            Some(index) => {
                let length = needle.chars().count();
                self.selection_anchor = Some(Position::from_index(index, &self.buffer));
                self.cursor = Position::from_index(index + length, &self.buffer);
                self.desired_column = self.cursor.column;
                self.last_edit = None;
            }
            None => self.message = Some(format!("No match for \"{needle}\"")),
        }
    }

    // ----- Mouse ----------------------------------------------------------------------

    /// A mouse press on `position`. `clicks` counts quick repeated clicks:
    /// 2 selects the word, 3 the line. `extend` (Shift held) extends the
    /// selection to there instead.
    pub fn mouse_down(&mut self, position: Position, clicks: usize, extend: bool) {
        self.reset_pending();
        self.last_edit = None;
        if let Mode::CommandLine(_) = self.mode {
            self.mode = self.base_mode();
        }
        let index = position.to_index(&self.buffer);
        let (start, end) = match clicks {
            2 => self.word_range_at(index),
            3.. => {
                let start = self.buffer.line_start(position.line);
                (start, self.buffer.line_start(position.line + 1))
            }
            _ => (index, index),
        };
        let start_position = Position::from_index(start, &self.buffer);
        let end_position = Position::from_index(end, &self.buffer);

        match self.keymap {
            Keymap::VsCode => {
                if extend {
                    self.selection_anchor.get_or_insert(self.cursor);
                } else {
                    // A drag from here selects; a plain click selects nothing.
                    self.selection_anchor = Some(start_position);
                }
                self.cursor = if extend { position } else { end_position };
            }
            Keymap::Vim => {
                if extend {
                    if !matches!(self.mode, Mode::Visual | Mode::VisualLine) {
                        self.enter_visual(Mode::Visual);
                    }
                    self.cursor = position;
                } else if clicks >= 3 {
                    self.cursor = start_position;
                    self.enter_visual(Mode::VisualLine);
                } else if clicks == 2 && end > start {
                    self.cursor = start_position;
                    self.enter_visual(Mode::Visual);
                    self.cursor = Position::from_index(end - 1, &self.buffer);
                } else {
                    if matches!(self.mode, Mode::Visual | Mode::VisualLine) {
                        self.mode = Mode::Normal;
                    }
                    self.cursor = position;
                }
            }
        }
        self.clamp_cursor();
        self.desired_column = self.cursor.column;
    }

    /// A middle click at `position`: pastes `text` right there (not after
    /// the cursor, nor over the selection, as [`Self::paste_text`] does).
    pub fn paste_at(&mut self, position: Position, text: &str) {
        if text.is_empty() {
            return;
        }
        self.mouse_down(position, 1, false);
        if self.keymap == Keymap::VsCode {
            return self.paste_text(text);
        }
        if self.mode != Mode::Insert {
            self.checkpoint();
        }
        let index = position.to_index(&self.buffer);
        self.buffer.insert(index, text);
        // After the text while inserting, else on its last char.
        let end = index + text.chars().count();
        let cursor = if self.mode == Mode::Insert { end } else { end - 1 };
        self.cursor = Position::from_index(cursor, &self.buffer);
        self.clamp_cursor();
        self.desired_column = self.cursor.column;
    }

    /// The mouse moved to `position` with the button held: extends the
    /// selection (Vim: in Visual mode).
    pub fn mouse_drag(&mut self, position: Position) {
        match self.keymap {
            Keymap::VsCode => {
                self.selection_anchor.get_or_insert(self.cursor);
            }
            Keymap::Vim => {
                if position == self.cursor {
                    return;
                }
                if !matches!(self.mode, Mode::Visual | Mode::VisualLine) {
                    self.enter_visual(Mode::Visual);
                }
            }
        }
        self.cursor = position;
        self.clamp_cursor();
        self.desired_column = self.cursor.column;
    }

    /// The word (letters, digits, `_`) around char `index`, as a char range;
    /// on other chars, the run of chars of the same kind.
    fn word_range_at(&self, index: usize) -> (usize, usize) {
        let kind = |ch: char| {
            if ch.is_alphanumeric() || ch == '_' {
                0
            } else if ch == '\n' || ch == '\r' {
                1
            } else if ch.is_whitespace() {
                2
            } else {
                3
            }
        };
        let Some(here) = self.buffer.char_at(index).map(kind) else {
            return (index, index);
        };
        if here == 1 {
            return (index, index); // Past the line's end: nothing.
        }
        let mut start = index;
        while start > 0 && self.buffer.char_at(start - 1).map(kind) == Some(here) {
            start -= 1;
        }
        let mut end = index + 1;
        while self.buffer.char_at(end).map(kind) == Some(here) {
            end += 1;
        }
        (start, end)
    }
}

#[cfg(test)]
mod tests {
    use crate::buffer::Buffer;
    use crate::editor::{Editor, Keymap, Mode};
    use crate::motion::Position;

    #[test]
    fn restore_lines_reverts_changes() {
        let lines = |items: &[&str]| items.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // Modified line back.
        let mut e = editor("a\nB\nc\n", Keymap::Vim);
        e.restore_lines(1, 1, &lines(&["b"]));
        assert_eq!(e.buffer().to_text(), "a\nb\nc\n");
        e.undo();
        assert_eq!(e.buffer().to_text(), "a\nB\nc\n");
        // Added lines removed.
        let mut e = editor("a\nnew\nmore\nc\n", Keymap::Vim);
        e.restore_lines(1, 2, &[]);
        assert_eq!(e.buffer().to_text(), "a\nc\n");
        // Deleted lines put back.
        let mut e = editor("a\nc\n", Keymap::Vim);
        e.restore_lines(1, 0, &lines(&["b1", "b2"]));
        assert_eq!(e.buffer().to_text(), "a\nb1\nb2\nc\n");
        // Added at the end, without a final line break.
        let mut e = editor("a\nnew", Keymap::Vim);
        e.restore_lines(1, 1, &[]);
        assert_eq!(e.buffer().to_text(), "a");
    }

    #[test]
    fn middle_click_pastes_where_clicked() {
        for keymap in [Keymap::Vim, Keymap::VsCode] {
            let mut editor = editor("one two\nthree\n", keymap);
            assert_eq!(editor.selected_text(), None);
            // Double click on "two": selected, and reading it changes nothing.
            editor.mouse_down(Position::new(0, 5), 2, false);
            assert_eq!(editor.selected_text().as_deref(), Some("two"), "{keymap:?}");
            assert_eq!(editor.selected_text().as_deref(), Some("two"), "{keymap:?}");
            // The selection isn't replaced; the end of a line works too.
            editor.paste_at(Position::new(1, 5), "two");
            assert_eq!(editor.buffer().to_text(), "one two\nthreetwo\n", "{keymap:?}");
            assert_eq!(editor.selected_text(), None);
            editor.paste_at(Position::new(0, 0), "a\nb ");
            assert_eq!(editor.buffer().to_text(), "a\nb one two\nthreetwo\n", "{keymap:?}");
            // Triple click: the whole line.
            editor.mouse_down(Position::new(2, 1), 3, false);
            assert_eq!(editor.selected_text().as_deref(), Some("threetwo\n"), "{keymap:?}");
        }
    }

    fn editor(text: &str, keymap: Keymap) -> Editor {
        let mut editor = Editor::new(Buffer::from_text(text, "test.rs"));
        editor.set_keymap(keymap);
        editor
    }

    fn text(editor: &Editor) -> String {
        editor.buffer().to_text()
    }

    #[test]
    fn comment_toggles_at_the_common_indentation() {
        let mut e = editor("fn a() {\n    x();\n\n    y();\n}", Keymap::VsCode);
        e.set_cursor(Position::new(1, 0));
        e.mouse_down(Position::new(1, 0), 1, false);
        e.mouse_drag(Position::new(3, 2));
        e.toggle_comment("//");
        assert_eq!(text(&e), "fn a() {\n    // x();\n\n    // y();\n}");
        e.mouse_down(Position::new(1, 0), 1, false);
        e.mouse_drag(Position::new(3, 2));
        e.toggle_comment("//");
        assert_eq!(text(&e), "fn a() {\n    x();\n\n    y();\n}");
    }

    #[test]
    fn copy_without_selection_copies_the_line_and_cut_removes_it() {
        let mut e = editor("one\ntwo\nthree", Keymap::VsCode);
        e.set_cursor(Position::new(1, 1));
        assert_eq!(e.copy_selection().as_deref(), Some("two\n"));
        assert_eq!(e.cut_selection().as_deref(), Some("two\n"));
        assert_eq!(text(&e), "one\nthree");
    }

    #[test]
    fn double_and_triple_click_select_word_and_line() {
        let mut e = editor("let value = 1;\nnext", Keymap::VsCode);
        e.mouse_down(Position::new(0, 6), 2, false);
        assert_eq!(e.copy_selection().as_deref(), Some("value"));
        e.mouse_down(Position::new(0, 6), 3, false);
        assert_eq!(e.copy_selection().as_deref(), Some("let value = 1;\n"));
    }

    #[test]
    fn find_starts_with_the_selection_in_both_keymaps() {
        // VS Code: select "value" with Shift+arrows.
        let mut e = editor("let value = 1;\nvalue", Keymap::VsCode);
        e.set_cursor(Position::new(0, 4));
        for _ in 0..5 {
            e.handle_key(crate::KeyPress::plain(crate::Key::Right).shifted());
        }
        assert_eq!(e.selected_search_text().as_deref(), Some("value"));
        e.start_find();
        assert_eq!(e.command_line().map(|(_, line)| line.text()), Some("value"));
        // Enter goes to the next one (on the second line).
        e.handle_key(crate::KeyPress::plain(crate::Key::Enter));
        assert_eq!(e.cursor().line, 1);

        // Vim: Visual mode `v` then `e` selects "value".
        let mut e = editor("let value = 1;\nvalue", Keymap::Vim);
        e.set_cursor(Position::new(0, 4));
        for key in ['v', 'e'] {
            e.handle_key(crate::KeyPress::plain(crate::Key::Char(key)));
        }
        assert_eq!(e.selected_search_text().as_deref(), Some("value"));
        // Several lines or none: nothing.
        let mut e = editor("a\nb", Keymap::Vim);
        assert_eq!(e.selected_search_text(), None);
        e.handle_key(crate::KeyPress::plain(crate::Key::Char('V')));
        assert_eq!(e.selected_search_text(), None);
    }

    #[test]
    fn the_cursor_moves_in_the_text_to_find() {
        for keymap in [Keymap::VsCode, Keymap::Vim] {
            let mut e = editor("one two\nthe two", keymap);
            let press = |e: &mut Editor, key| e.handle_key(crate::KeyPress::plain(key));
            let typed = |e: &Editor| e.command_line().map(|(_, line)| line.text().to_string());
            e.start_find();
            for ch in "he to".chars() {
                press(&mut e, crate::Key::Char(ch));
            }
            press(&mut e, crate::Key::Left);
            press(&mut e, crate::Key::Char('w'));
            press(&mut e, crate::Key::Home);
            press(&mut e, crate::Key::Backspace);
            press(&mut e, crate::Key::Char('t'));
            assert_eq!(typed(&e).as_deref(), Some("the two"));
            // By word, and pasting at the cursor.
            e.handle_key(crate::KeyPress::ctrl(crate::Key::Right));
            e.paste_text("m");
            assert_eq!(typed(&e).as_deref(), Some("them two"));
            press(&mut e, crate::Key::Backspace);
            assert_eq!(e.cursor(), Position::new(0, 0), "the file's cursor stays");
            press(&mut e, crate::Key::Enter);
            assert_eq!(e.cursor().line, 1);
        }
    }

    #[test]
    fn find_selects_matches_in_turn() {
        let mut e = editor("ab x ab y ab", Keymap::VsCode);
        e.start_find();
        for ch in "ab".chars() {
            e.handle_key(crate::KeyPress::plain(crate::Key::Char(ch)));
        }
        e.handle_key(crate::KeyPress::plain(crate::Key::Enter));
        assert_eq!(e.mode(), Mode::Insert);
        let first = e.selection().unwrap().start;
        e.find_next(true);
        let second = e.selection().unwrap().start;
        assert_ne!(first, second);
        e.find_next(false);
        assert_eq!(e.selection().unwrap().start, first);
    }

    #[test]
    fn vim_mouse_drag_enters_visual_and_select_all() {
        let mut e = editor("hello world", Keymap::Vim);
        e.mouse_down(Position::new(0, 0), 1, false);
        e.mouse_drag(Position::new(0, 4));
        assert_eq!(e.mode(), Mode::Visual);
        assert_eq!(e.copy_selection().as_deref(), Some("hello"));
        e.select_all();
        assert_eq!(e.mode(), Mode::Visual);
    }

    #[test]
    fn move_and_duplicate_and_delete_lines() {
        let mut e = editor("a\nb\nc", Keymap::VsCode);
        e.set_cursor(Position::new(2, 0));
        e.move_lines(true);
        assert_eq!(text(&e), "a\nc\nb");
        e.duplicate_lines(false);
        assert_eq!(text(&e), "a\nc\nc\nb");
        assert_eq!(e.cursor().line, 2);
        e.delete_lines();
        assert_eq!(text(&e), "a\nc\nb");
    }
}
