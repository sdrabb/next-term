//! VS Code-style editing: there are no modes, keys always type, and the
//! selection is made with Shift (Shift+arrows, Shift+Home...) or the mouse.
//!
//! What this file handles (the keys that reach the editor):
//! - typing, Enter (keeps the indentation), Tab / Shift+Tab (indent; with
//!   several lines selected, indents or outdents them all);
//! - Backspace / Delete, by word with Ctrl or Alt, or the selection;
//! - arrows, Home / End (Home goes to the first non-blank first), Page
//!   Up / Down; Ctrl or Alt + Left / Right move by word, Ctrl+Home / End to
//!   the start / end of the file; any of them with Shift selects;
//! - Alt+Up / Down moves the lines, Shift+Alt+Up / Down copies them;
//! - Ctrl+Enter opens a line below; Escape drops the selection.
//!
//! Shortcuts with a platform-specific modifier (copy, paste, undo, select
//! all, comment, find, go to line...) are key bindings in the app, which
//! call the shared commands in [`super::commands`].
//!
//! The selection runs from `selection_anchor` to the cursor; the cursor may
//! sit after a line's last char (the editor stays in `Mode::Insert`).

use super::{EditKind, Editor, Key, KeyPress, Mode, Selection, ordered};
use crate::motion::{self, Position};

/// The way keys work in the editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Keymap {
    /// Vim: Normal / Insert / Visual modes (the default).
    #[default]
    Vim,
    /// VS Code: always typing, Shift selects.
    VsCode,
}

impl Keymap {
    /// The name used in the settings and shown to the user.
    pub fn name(self) -> &'static str {
        match self {
            Keymap::Vim => "vim",
            Keymap::VsCode => "vscode",
        }
    }

    /// Parses a setting value: "vim" or "vscode" (also "vs code", "code").
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_lowercase().replace(' ', "").as_str() {
            "vim" => Some(Keymap::Vim),
            "vscode" | "code" => Some(Keymap::VsCode),
            _ => None,
        }
    }

    /// The other keymap (for a toggle).
    pub fn other(self) -> Self {
        match self {
            Keymap::Vim => Keymap::VsCode,
            Keymap::VsCode => Keymap::Vim,
        }
    }
}

impl Editor {
    /// The current keymap.
    pub fn keymap(&self) -> Keymap {
        self.keymap
    }

    /// Switches keymap: VS Code starts typing right away; Vim goes back to
    /// Normal mode. Anything half typed or selected is dropped.
    pub fn set_keymap(&mut self, keymap: Keymap) {
        self.keymap = keymap;
        self.reset_pending();
        self.selection_anchor = None;
        self.last_edit = None;
        self.mode = self.base_mode();
        self.clamp_cursor();
    }

    // ----- Selection ------------------------------------------------------------

    /// The selected char range (start..end, end excluded), if any.
    pub(super) fn selection_range(&self) -> Option<std::ops::Range<usize>> {
        let anchor = self.selection_anchor?;
        let (start, end) = ordered(anchor, self.cursor);
        let range = start.to_index(&self.buffer)..end.to_index(&self.buffer);
        (!range.is_empty()).then_some(range)
    }

    /// The selection for drawing (whose `end` is inclusive).
    pub(super) fn vscode_selection(&self) -> Option<Selection> {
        let range = self.selection_range()?;
        Some(Selection {
            start: Position::from_index(range.start, &self.buffer),
            end: Position::from_index(range.end - 1, &self.buffer),
            linewise: false,
        })
    }

    /// Deletes the selected text, if any, leaving the cursor where it was.
    /// Returns whether something was deleted.
    pub(super) fn delete_selection(&mut self) -> bool {
        let range = self.selection_range();
        self.selection_anchor = None;
        let Some(range) = range else {
            return false;
        };
        self.buffer.remove(range.start, range.end);
        self.cursor = Position::from_index(range.start, &self.buffer);
        self.desired_column = self.cursor.column;
        true
    }

    /// Moves the cursor to `target`. With `extend` (Shift held) the
    /// selection grows from where the cursor was; without, it's dropped.
    /// `vertical` moves keep the remembered column.
    fn move_cursor(&mut self, target: Position, extend: bool, vertical: bool) {
        if extend {
            self.selection_anchor.get_or_insert(self.cursor);
        } else {
            self.selection_anchor = None;
        }
        self.cursor = target;
        self.clamp_cursor();
        if !vertical {
            self.desired_column = self.cursor.column;
        }
        self.last_edit = None; // The next change is a new undo step.
    }

    // ----- Keys -----------------------------------------------------------------

    /// Handles a key in VS Code mode. Returns false if it means nothing.
    pub(super) fn vscode_key(&mut self, press: KeyPress) -> bool {
        self.message = None;
        self.mode = Mode::Insert;
        // Word-wise moves and deletes: Ctrl on Linux, Alt (Option) on macOS.
        let by_word = press.ctrl || press.alt;
        let extend = press.shift;
        match press.key {
            Key::Char(ch) if !press.ctrl => self.type_text(&ch.to_string()),
            Key::Enter if press.ctrl => self.open_line_below(),
            Key::Enter => {
                let indentation = motion::indentation(&self.buffer, self.cursor.line);
                self.type_text(&format!("\n{indentation}"));
            }
            Key::Tab => {
                // A selection crossing a line break indents its lines (as
                // in VS Code); one inside a line is replaced by the indent.
                let multi_line = self
                    .selection_range()
                    .is_some_and(|range| self.buffer.slice(range.start, range.end).contains('\n'));
                if press.shift || multi_line {
                    self.indent_lines(press.shift);
                } else {
                    let unit = self.indent_unit.clone();
                    self.type_text(&unit);
                }
            }
            Key::Backspace => self.delete_backward(by_word),
            Key::Delete => self.delete_forward(by_word),
            Key::Escape => {
                self.selection_anchor = None;
            }
            Key::Up | Key::Down if press.alt => {
                let up = press.key == Key::Up;
                if press.shift {
                    self.duplicate_lines(up);
                } else {
                    self.move_lines(up);
                }
            }
            Key::Left => {
                let index = self.cursor.to_index(&self.buffer);
                let target = match self.selection_range() {
                    // Left on a selection goes to its start.
                    Some(range) if !extend => range.start,
                    _ if by_word => motion::previous_word_start(&self.buffer, index),
                    _ => index.saturating_sub(1),
                };
                self.move_cursor(Position::from_index(target, &self.buffer), extend, false);
            }
            Key::Right => {
                let index = self.cursor.to_index(&self.buffer);
                let length = self.buffer.len_chars();
                let target = match self.selection_range() {
                    Some(range) if !extend => range.end,
                    _ if by_word => (motion::word_end(&self.buffer, index) + 1).min(length),
                    _ => (index + 1).min(length),
                };
                self.move_cursor(Position::from_index(target, &self.buffer), extend, false);
            }
            Key::Up | Key::Down | Key::PageUp | Key::PageDown => {
                let step = match press.key {
                    Key::Up | Key::Down => 1,
                    _ => self.viewport_lines.max(1),
                };
                let last = self.buffer.line_count().saturating_sub(1);
                let line = match press.key {
                    Key::Up | Key::PageUp => self.cursor.line.saturating_sub(step),
                    _ => (self.cursor.line + step).min(last),
                };
                let target = Position::new(line, self.desired_column);
                self.move_cursor(target, extend, true);
            }
            Key::Home if press.ctrl => self.move_cursor(Position::new(0, 0), extend, false),
            Key::End if press.ctrl => {
                let end = Position::from_index(self.buffer.len_chars(), &self.buffer);
                self.move_cursor(end, extend, false);
            }
            Key::Home => {
                // First to the first non-blank char; pressed there, to column 0.
                let first = motion::first_non_blank(&self.buffer, self.cursor.line);
                let column = if self.cursor.column == first {
                    0
                } else {
                    first
                };
                self.move_cursor(Position::new(self.cursor.line, column), extend, false);
            }
            Key::End => {
                let length = self.buffer.line_len(self.cursor.line);
                self.move_cursor(Position::new(self.cursor.line, length), extend, false);
            }
            _ => return false,
        }
        self.clamp_cursor();
        true
    }

    /// Types `text`, replacing the selection. Consecutive typing is undone
    /// in one step.
    fn type_text(&mut self, text: &str) {
        if self.selection_range().is_some() {
            self.checkpoint();
            self.delete_selection();
            self.last_edit = Some(EditKind::Typing);
        } else {
            self.begin_edit(EditKind::Typing);
        }
        self.insert_text(text);
        self.desired_column = self.cursor.column;
    }

    /// Backspace: the selection, else the char (or word) before the cursor.
    fn delete_backward(&mut self, by_word: bool) {
        if self.selection_range().is_some() {
            self.checkpoint();
            self.last_edit = None;
            self.delete_selection();
            return;
        }
        let index = self.cursor.to_index(&self.buffer);
        if index == 0 {
            return;
        }
        let start = if by_word {
            motion::previous_word_start(&self.buffer, index)
        } else if index >= 2
            && self.buffer.char_at(index - 1) == Some('\n')
            && self.buffer.char_at(index - 2) == Some('\r')
        {
            index - 2 // A Windows line break goes as one.
        } else {
            index - 1
        };
        self.begin_edit(EditKind::Deleting);
        self.buffer.remove(start, index);
        self.cursor = Position::from_index(start, &self.buffer);
        self.desired_column = self.cursor.column;
    }

    /// Delete: the selection, else the char (or word) after the cursor.
    fn delete_forward(&mut self, by_word: bool) {
        if self.selection_range().is_some() {
            self.checkpoint();
            self.last_edit = None;
            self.delete_selection();
            return;
        }
        let index = self.cursor.to_index(&self.buffer);
        let length = self.buffer.len_chars();
        if index >= length {
            return;
        }
        let end = if by_word {
            (motion::word_end(&self.buffer, index) + 1).min(length)
        } else {
            index + 1
        };
        self.begin_edit(EditKind::Deleting);
        self.buffer.remove(index, end);
    }

    /// Ctrl+Enter: a new line below this one, with its indentation.
    fn open_line_below(&mut self) {
        self.checkpoint();
        self.last_edit = None;
        self.selection_anchor = None;
        let line = self.cursor.line;
        let indentation = motion::indentation(&self.buffer, line);
        let end = self.buffer.line_start(line) + self.buffer.line_len(line);
        self.buffer.insert(end, &format!("\n{indentation}"));
        self.cursor = Position::new(line + 1, indentation.chars().count());
        self.desired_column = self.cursor.column;
    }

    /// Starts a change of `kind`: a new undo step unless it continues a run
    /// of the same kind (typing a word is undone at once, as in VS Code).
    fn begin_edit(&mut self, kind: EditKind) {
        if self.last_edit != Some(kind) {
            self.checkpoint();
            self.last_edit = Some(kind);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buffer::Buffer;

    fn editor(text: &str) -> Editor {
        let mut editor = Editor::new(Buffer::from_text(text, "test.txt"));
        editor.set_keymap(Keymap::VsCode);
        editor
    }

    fn press(editor: &mut Editor, key: Key) {
        editor.handle_key(KeyPress::plain(key));
    }

    fn type_str(editor: &mut Editor, text: &str) {
        for ch in text.chars() {
            press(editor, Key::Char(ch));
        }
    }

    fn text(editor: &Editor) -> String {
        editor.buffer().to_text()
    }

    #[test]
    fn keys_type_right_away_and_undo_in_one_step() {
        let mut e = editor("world");
        type_str(&mut e, "hello ");
        assert_eq!(text(&e), "hello world");
        assert_eq!(e.mode_name(), "VS CODE");
        // "i", "Escape" and other Vim keys are just text here.
        type_str(&mut e, "i");
        e.undo();
        assert_eq!(text(&e), "world");
    }

    #[test]
    fn shift_arrows_select_and_typing_replaces() {
        let mut e = editor("hello world");
        for _ in 0..5 {
            e.handle_key(KeyPress::plain(Key::Right).shifted());
        }
        let selection = e.selection().unwrap();
        assert_eq!(
            (selection.start, selection.end),
            (Position::new(0, 0), Position::new(0, 4))
        );
        type_str(&mut e, "bye");
        assert_eq!(text(&e), "bye world");
        assert!(e.selection().is_none());
        // One undo restores the selected word.
        e.undo();
        assert_eq!(text(&e), "hello world");
    }

    #[test]
    fn word_moves_and_word_delete() {
        let mut e = editor("one two three");
        e.handle_key(KeyPress::ctrl(Key::End));
        e.handle_key(KeyPress::ctrl(Key::Backspace));
        assert_eq!(text(&e), "one two ");
        e.handle_key(KeyPress::plain(Key::Left).alted());
        assert_eq!(e.cursor(), Position::new(0, 4));
    }

    #[test]
    fn home_toggles_between_indentation_and_column_zero() {
        let mut e = editor("    code");
        press(&mut e, Key::End);
        press(&mut e, Key::Home);
        assert_eq!(e.cursor().column, 4);
        press(&mut e, Key::Home);
        assert_eq!(e.cursor().column, 0);
    }

    #[test]
    fn enter_keeps_indentation_and_alt_moves_lines() {
        let mut e = editor("  a\nb");
        press(&mut e, Key::End);
        press(&mut e, Key::Enter);
        type_str(&mut e, "x");
        assert_eq!(text(&e), "  a\n  x\nb");
        e.handle_key(KeyPress::plain(Key::Up).alted());
        assert_eq!(text(&e), "  x\n  a\nb");
        assert_eq!(e.cursor().line, 0);
    }

    #[test]
    fn tab_indents_a_multi_line_selection() {
        let mut e = editor("a\nb\nc");
        // Down to the start of "c": lines a and b (not c, as in VS Code).
        e.handle_key(KeyPress::plain(Key::Down).shifted());
        e.handle_key(KeyPress::plain(Key::Down).shifted());
        press(&mut e, Key::Tab);
        assert_eq!(text(&e), "    a\n    b\nc");
        e.handle_key(KeyPress::plain(Key::Tab).shifted());
        assert_eq!(text(&e), "a\nb\nc");
    }

    #[test]
    fn switching_back_to_vim() {
        let mut e = editor("abc");
        press(&mut e, Key::End);
        e.set_keymap(Keymap::Vim);
        assert_eq!(e.mode(), Mode::Normal);
        assert_eq!(
            e.cursor(),
            Position::new(0, 2),
            "Normal mode sits on a char"
        );
        assert_eq!(Keymap::parse("VS Code"), Some(Keymap::VsCode));
    }
}
