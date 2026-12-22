//! An editor for one buffer, with two ways of typing ([`Keymap`]):
//! Vim-style modal editing (the default), or VS Code-style editing.
//!
//! [`Editor`] receives keystrokes ([`KeyPress`]) and changes the text and
//! cursor the way Vim (or VS Code) would. It has no UI: the app draws the
//! buffer, cursor and status line from the editor's state and forwards keys
//! and mouse clicks to it.
//!
//! The code is split by concern:
//! - this file: the editor's state, and Vim's modes and commands;
//! - [`vscode`]: VS Code-style keys (always typing; Shift+arrows select);
//! - [`commands`]: editing commands both keymaps share, also used by menus
//!   and shortcuts (copy/cut, comment lines, move lines, find, the mouse).
//!
//! ## Modes
//! - **Normal**: keys are commands (move, delete, yank, ...).
//! - **Insert**: keys type text. `Esc` goes back to Normal.
//! - **Visual** / **Visual line**: motions extend a selection; `d`, `y`,
//!   `c` act on it.
//! - **Command line**: typing after `:` (commands) or `/` (search).
//!
//! ## Supported commands (a practical subset of Vim)
//! - Motions: `h j k l` and arrows, `w b e`, `0 ^ $`, `gg G`, Home/End,
//!   Ctrl+D/U (half page), Ctrl+F/B (page), `n N` (repeat search).
//!   Most take a count: `3j`, `5w`, `42G`.
//! - Operators with a motion, or doubled for whole lines: `d c y`
//!   (`dw`, `d$`, `cw`, `yy`, `3dd`, ...). Shortcuts `x D C Y`.
//! - Insert: `i a I A o O`. Visual: `v V`. Paste: `p P`. Join: `J`.
//!   Replace one char: `r<c>`. Undo / redo: `u` / Ctrl+R.
//! - Command line: `:w`, `:q`, `:q!`, `:wq`, `:x`, `:<line>`, `/<text>`.
//!
//! Yanked and deleted text goes to an internal register and is also
//! offered to the system clipboard (see [`EditorEvent::CopyToClipboard`]).

use ropey::Rope;

use crate::reload::{DiskStamp, Reload};
use crate::buffer::Buffer;
use crate::line_edit::LineEdit;
use crate::motion::{self, Position};

mod commands;
mod vscode;

pub use vscode::Keymap;

/// How many undo steps are kept.
const UNDO_LIMIT: usize = 1000;

/// The editor's mode (see the module docs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Normal,
    Insert,
    Visual,
    VisualLine,
    /// Typing a command after `:` or a search after `/`.
    CommandLine(CommandKind),
}

/// What the command line is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandKind {
    /// `:` commands such as `:w`.
    Command,
    /// `/` forward search.
    Search,
}

/// A key, independent of any UI framework.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// A typed character (already shifted, e.g. `'A'` or `'$'`).
    Char(char),
    Enter,
    Escape,
    Backspace,
    Delete,
    Tab,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
}

/// A key plus the modifiers held with it. (Shift is already applied to
/// typed characters; the flag matters for other keys, e.g. Shift+Left.)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyPress {
    pub key: Key,
    pub ctrl: bool,
    pub shift: bool,
    /// Alt (Option on macOS).
    pub alt: bool,
}

impl KeyPress {
    /// A key without modifiers.
    pub fn plain(key: Key) -> Self {
        Self {
            key,
            ctrl: false,
            shift: false,
            alt: false,
        }
    }

    /// A key with Ctrl.
    pub fn ctrl(key: Key) -> Self {
        Self {
            ctrl: true,
            ..Self::plain(key)
        }
    }

    /// The same key with Shift too.
    pub fn shifted(self) -> Self {
        Self {
            shift: true,
            ..self
        }
    }

    /// The same key with Alt too.
    pub fn alted(self) -> Self {
        Self { alt: true, ..self }
    }
}

/// Things the editor asks the app to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditorEvent {
    /// Close this editor (`:q`, `:wq`, ...).
    Close,
    /// Put this text on the system clipboard (after a yank or delete).
    CopyToClipboard(String),
    /// The file was saved (`:w`, Ctrl+S, ...), with this many lines.
    Saved(usize),
    /// Saving failed, with this error.
    SaveFailed(String),
}

/// The selected text in Visual mode, for drawing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selection {
    /// First selected position.
    pub start: Position,
    /// Last selected position (inclusive).
    pub end: Position,
    /// Whole lines are selected (Visual line mode).
    pub linewise: bool,
}

/// Text held by yank/delete, for pasting.
#[derive(Debug, Clone, Default)]
struct Register {
    text: String,
    /// Whole lines: pasted as new lines rather than inside a line.
    linewise: bool,
}

/// The kind of the last change, so a run of typing (or deleting) is undone
/// in one step in VS Code mode, as there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditKind {
    Typing,
    Deleting,
}

/// A saved state for undo/redo. Copying a rope is cheap (shared chunks).
#[derive(Debug, Clone)]
struct Snapshot {
    text: Rope,
    cursor: Position,
}

/// An operator waiting for its motion (`d`, `c`, `y`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Operator {
    Delete,
    Change,
    Yank,
}

/// A key that needs another key to complete it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Prefix {
    /// `g`, waiting for the second `g` of `gg`.
    G,
    /// `r`, waiting for the replacement char.
    Replace,
}

/// Cursor movements usable alone or after an operator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Motion {
    Left,
    Right,
    Up,
    Down,
    WordStart,
    WordBack,
    WordEnd,
    LineStart,
    FirstNonBlank,
    LineEnd,
    FileStart,
    FileEnd,
    HalfPageDown,
    HalfPageUp,
    PageDown,
    PageUp,
    SearchNext,
    SearchPrevious,
}

/// How an operator treats the text between the cursor and a motion's target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MotionKind {
    /// Up to, but not including, the target (`w`, `h`, `0`).
    Exclusive,
    /// Including the target char (`e`, `$`).
    Inclusive,
    /// Whole lines from the cursor's line to the target's (`j`, `G`).
    Linewise,
}

/// An editor for one buffer (see the module docs).
pub struct Editor {
    buffer: Buffer,
    /// Vim or VS Code keys.
    keymap: Keymap,
    /// VS Code mode: the other end of the selection, if there is one (it
    /// runs between this and the cursor).
    selection_anchor: Option<Position>,
    /// VS Code mode: the kind of the last change, to group undo steps.
    last_edit: Option<EditKind>,
    mode: Mode,
    cursor: Position,
    /// The column `j`/`k` try to return to after passing short lines.
    desired_column: usize,
    /// The other end of the selection in Visual mode.
    anchor: Position,
    /// Digits typed before a command, e.g. the 3 in `3dd`.
    count: Option<usize>,
    /// Operator typed, waiting for a motion.
    operator: Option<Operator>,
    /// Key waiting for its second half.
    prefix: Option<Prefix>,
    register: Register,
    undo_stack: Vec<Snapshot>,
    redo_stack: Vec<Snapshot>,
    /// Text typed after `:` or `/`.
    command_line: LineEdit,
    /// The last search, for `n` and `N`.
    last_search: Option<String>,
    /// A message for the status line (errors, "written", ...).
    message: Option<String>,
    /// How many lines are visible, for page-sized moves. Set by the UI.
    viewport_lines: usize,
    /// Indentation inserted by Tab: a tab, or spaces, to match the file.
    indent_unit: String,
    /// Requests for the app, collected until it asks for them.
    events: Vec<EditorEvent>,
    /// The version on disk, written by another program, that a save was
    /// told may be overwritten (see [`Editor::save`]).
    may_overwrite: Option<DiskStamp>,
}

impl Editor {
    /// An editor for `buffer`, in Normal mode at the top.
    pub fn new(buffer: Buffer) -> Self {
        let indent_unit = if buffer.uses_tabs() {
            "\t".to_string()
        } else {
            "    ".to_string()
        };
        Self {
            buffer,
            keymap: Keymap::Vim,
            selection_anchor: None,
            last_edit: None,
            mode: Mode::Normal,
            cursor: Position::default(),
            desired_column: 0,
            anchor: Position::default(),
            count: None,
            operator: None,
            prefix: None,
            register: Register::default(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            command_line: LineEdit::default(),
            last_search: None,
            message: None,
            viewport_lines: 30,
            indent_unit,
            events: Vec::new(),
            may_overwrite: None,
        }
    }

    // ----- State for the UI -------------------------------------------------

    /// The file was renamed or moved: save to `path` from now on.
    pub fn set_path(&mut self, path: impl Into<std::path::PathBuf>) {
        self.buffer.set_path(path);
    }

    pub fn buffer(&self) -> &Buffer {
        &self.buffer
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn cursor(&self) -> Position {
        self.cursor
    }

    /// The status line message, if any.
    pub fn message(&self) -> Option<&str> {
        self.message.as_deref()
    }

    /// The command line being typed, with its prompt (`:` or `/`).
    pub fn command_line(&self) -> Option<(char, &LineEdit)> {
        match self.mode {
            Mode::CommandLine(CommandKind::Command) => Some((':', &self.command_line)),
            Mode::CommandLine(CommandKind::Search) => Some(('/', &self.command_line)),
            _ => None,
        }
    }

    /// The selection: in Visual modes, or a VS Code-style selection.
    pub fn selection(&self) -> Option<Selection> {
        if self.keymap == Keymap::VsCode {
            return self.vscode_selection();
        }
        let linewise = match self.mode {
            Mode::Visual => false,
            Mode::VisualLine => true,
            _ => return None,
        };
        let (start, end) = ordered(self.anchor, self.cursor);
        Some(Selection {
            start,
            end,
            linewise,
        })
    }

    /// True while a command is half typed (a count, an operator like `d`,
    /// or a key like `r` waiting for its character). The next key belongs
    /// to that command, so the app shouldn't take it (e.g. as a leader key).
    pub fn is_awaiting_key(&self) -> bool {
        self.count.is_some() || self.operator.is_some() || self.prefix.is_some()
    }

    /// Short mode name for the status line.
    pub fn mode_name(&self) -> &'static str {
        match (self.keymap, self.mode) {
            (Keymap::VsCode, Mode::CommandLine(CommandKind::Search)) => return "FIND",
            (Keymap::VsCode, Mode::CommandLine(CommandKind::Command)) => return "GO TO",
            (Keymap::VsCode, _) => return "VS CODE",
            (Keymap::Vim, _) => {}
        }
        match self.mode {
            Mode::Normal => "NORMAL",
            Mode::Insert => "INSERT",
            Mode::Visual => "VISUAL",
            Mode::VisualLine => "V-LINE",
            Mode::CommandLine(_) => "COMMAND",
        }
    }

    /// Takes the requests made since the last call.
    pub fn take_events(&mut self) -> Vec<EditorEvent> {
        std::mem::take(&mut self.events)
    }

    /// Tells the editor how many lines fit on screen.
    pub fn set_viewport_lines(&mut self, lines: usize) {
        self.viewport_lines = lines.max(1);
    }

    // ----- Actions from the UI -----------------------------------------------

    /// Moves the cursor (e.g. to a search result), leaving Visual mode and
    /// dropping any selection.
    pub fn set_cursor(&mut self, position: Position) {
        if matches!(self.mode, Mode::Visual | Mode::VisualLine) {
            self.mode = Mode::Normal;
        }
        self.selection_anchor = None;
        self.last_edit = None;
        self.cursor = position;
        self.clamp_cursor();
        self.desired_column = self.cursor.column;
    }

    /// Pastes text from the system clipboard: at the cursor in Insert
    /// mode, after it otherwise.
    pub fn paste_text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        if let Mode::CommandLine(_) = self.mode {
            self.command_line
                .insert(text.lines().next().unwrap_or_default());
            return;
        }
        if self.keymap == Keymap::VsCode {
            // Replaces the selection, as one undo step.
            self.checkpoint();
            self.last_edit = None;
            self.delete_selection();
            self.insert_text(text);
            return;
        }
        if self.mode != Mode::Insert {
            self.checkpoint();
        }
        let mut index = self.cursor.to_index(&self.buffer);
        if self.mode != Mode::Insert && self.buffer.line_len(self.cursor.line) > 0 {
            index += 1;
        }
        self.buffer.insert(index, text);
        let end = index + text.chars().count();
        self.cursor = Position::from_index(end.saturating_sub(1).max(index), &self.buffer);
        if self.mode == Mode::Insert {
            self.cursor = Position::from_index(end, &self.buffer);
        }
        self.clamp_cursor();
    }

    /// Takes in the file's new version: the cursor and the selection stay
    /// with their lines, and undo brings the old text back.
    pub fn reload(&mut self, reload: Reload) {
        if !reload.same {
            self.checkpoint();
            self.last_edit = None;
            let shift = reload.shift;
            for position in [&mut self.cursor, &mut self.anchor].into_iter().chain(&mut self.selection_anchor) {
                position.line = shift.apply(position.line);
            }
        }
        self.buffer.take_from_disk(reload.buffer);
        self.may_overwrite = None;
        if !reload.same {
            for position in std::iter::once(&mut self.anchor).chain(&mut self.selection_anchor) {
                position.line = position.line.min(self.buffer.line_count().saturating_sub(1));
                position.column = position.column.min(self.buffer.line_len(position.line));
            }
            self.clamp_cursor();
        }
    }

    /// Lets the next save overwrite the version on disk now.
    pub fn allow_overwrite(&mut self) {
        self.may_overwrite = DiskStamp::of(self.buffer.path());
    }

    /// Saves the buffer, reporting the result on the status line. If
    /// another program changed the file meanwhile, the first try only says
    /// so; saving again overwrites it.
    pub fn save(&mut self) -> bool {
        let allowed = self.may_overwrite.is_some() && self.may_overwrite == DiskStamp::of(self.buffer.path());
        if !allowed && self.buffer.changed_on_disk() {
            self.allow_overwrite();
            let warning = "the file changed on disk; save again to overwrite it";
            self.message = Some(format!("Not saved: {warning}"));
            self.events.push(EditorEvent::SaveFailed(warning.into()));
            return false;
        }
        match self.buffer.save() {
            Ok(()) => {
                self.message = Some(format!(
                    "\"{}\" written, {} lines",
                    self.buffer.path().display(),
                    self.buffer.line_count()
                ));
                self.events.push(EditorEvent::Saved(self.buffer.line_count()));
                true
            }
            Err(error) => {
                self.message = Some(format!("Save failed: {error:#}"));
                self.events.push(EditorEvent::SaveFailed(format!("{error:#}")));
                false
            }
        }
    }

    /// Handles one keystroke. Returns false if the key means nothing here,
    /// so the app can use it for something else.
    pub fn handle_key(&mut self, key: KeyPress) -> bool {
        if self.keymap == Keymap::VsCode && !matches!(self.mode, Mode::CommandLine(_)) {
            return self.vscode_key(key);
        }
        match self.mode {
            Mode::Normal => {
                self.message = None;
                self.normal_key(key)
            }
            Mode::Insert => self.insert_key(key),
            Mode::Visual | Mode::VisualLine => self.visual_key(key),
            Mode::CommandLine(kind) => self.command_line_key(kind, key),
        }
    }

    // ----- Normal mode --------------------------------------------------------

    fn normal_key(&mut self, press: KeyPress) -> bool {
        // Second half of a two-key command.
        if let Some(prefix) = self.prefix.take() {
            return self.finish_prefix(prefix, press);
        }

        if press.ctrl {
            let motion = match press.key {
                Key::Char('d') => Motion::HalfPageDown,
                Key::Char('u') => Motion::HalfPageUp,
                Key::Char('f') => Motion::PageDown,
                Key::Char('b') => Motion::PageUp,
                Key::Char('r') => {
                    self.reset_pending();
                    self.redo();
                    return true;
                }
                _ => return false,
            };
            self.run_motion(motion);
            return true;
        }

        // A count: digits before a command (0 alone means "start of line").
        if let Key::Char(digit @ '0'..='9') = press.key
            && (digit != '0' || self.count.is_some())
        {
            let value = digit.to_digit(10).unwrap_or(0) as usize;
            self.count = Some(
                self.count
                    .unwrap_or(0)
                    .saturating_mul(10)
                    .saturating_add(value),
            );
            return true;
        }

        if let Some(motion) = motion_for_key(press.key) {
            self.run_motion(motion);
            return true;
        }

        let Key::Char(ch) = press.key else {
            // Escape cancels anything half-typed.
            if press.key == Key::Escape {
                self.reset_pending();
                return true;
            }
            return false;
        };

        match ch {
            'd' | 'c' | 'y' => {
                let operator = match ch {
                    'd' => Operator::Delete,
                    'c' => Operator::Change,
                    _ => Operator::Yank,
                };
                if self.operator == Some(operator) {
                    // Doubled (`dd`, `cc`, `yy`): whole lines.
                    self.operator = None;
                    let count = self.take_count();
                    let last = (self.cursor.line + count - 1).min(self.buffer.line_count() - 1);
                    self.apply_linewise(operator, self.cursor.line, last);
                } else {
                    self.operator = Some(operator);
                }
            }
            'g' => self.prefix = Some(Prefix::G),
            'r' => self.prefix = Some(Prefix::Replace),
            'x' => {
                let count = self.take_count();
                self.operator = Some(Operator::Delete);
                self.apply_operator_to(self.cursor_char_range(count), false);
            }
            'D' => self.operator_then_motion(Operator::Delete, Motion::LineEnd),
            'C' => self.operator_then_motion(Operator::Change, Motion::LineEnd),
            'Y' => {
                let line = self.cursor.line;
                self.reset_pending();
                self.apply_linewise(Operator::Yank, line, line);
            }
            'p' | 'P' => {
                let count = self.take_count();
                self.reset_pending();
                self.paste_register(ch == 'p', count);
            }
            'u' => {
                self.reset_pending();
                self.undo();
            }
            'i' => self.enter_insert(self.cursor.column),
            'a' => {
                let column = (self.cursor.column + 1).min(self.buffer.line_len(self.cursor.line));
                self.enter_insert(column);
            }
            'I' => self.enter_insert(motion::first_non_blank(&self.buffer, self.cursor.line)),
            'A' => self.enter_insert(self.buffer.line_len(self.cursor.line)),
            'o' => self.open_line(true),
            'O' => self.open_line(false),
            'v' => self.enter_visual(Mode::Visual),
            'V' => self.enter_visual(Mode::VisualLine),
            'J' => {
                self.reset_pending();
                self.join_lines();
            }
            ':' => self.enter_command_line(CommandKind::Command),
            '/' => self.enter_command_line(CommandKind::Search),
            _ => {
                self.reset_pending();
                return false;
            }
        }
        true
    }

    /// Completes `gg` or `r<c>`.
    fn finish_prefix(&mut self, prefix: Prefix, press: KeyPress) -> bool {
        match (prefix, press.key) {
            (Prefix::G, Key::Char('g')) => self.run_motion(Motion::FileStart),
            (Prefix::Replace, Key::Char(ch)) if self.buffer.line_len(self.cursor.line) > 0 => {
                self.reset_pending();
                self.checkpoint();
                let index = self.cursor.to_index(&self.buffer);
                self.buffer.remove(index, index + 1);
                self.buffer.insert(index, &ch.to_string());
            }
            _ => self.reset_pending(),
        }
        true
    }

    /// Moves the cursor, or, with an operator pending, applies it.
    fn run_motion(&mut self, motion: Motion) {
        let explicit_count = self.count;
        let count = self.take_count();
        let Some(operator) = self.operator.take() else {
            let (target, _) = self.motion_target(motion, count, explicit_count);
            self.move_to(target, motion);
            return;
        };

        // `cw` behaves like `ce` on a word: it doesn't eat the space after.
        let motion = match (operator, motion) {
            (Operator::Change, Motion::WordStart)
                if self
                    .char_under_cursor()
                    .is_some_and(|ch| !ch.is_whitespace()) =>
            {
                Motion::WordEnd
            }
            _ => motion,
        };
        let (target, kind) = self.motion_target(motion, count, explicit_count);
        self.operator = Some(operator);
        if kind == MotionKind::Linewise {
            self.operator = None;
            let (first, last) = ordered(self.cursor, target);
            self.apply_linewise(operator, first.line, last.line);
            return;
        }
        let (start, end) = ordered(self.cursor, target);
        let start_index = start.to_index(&self.buffer);
        let mut end_index = end.to_index(&self.buffer);
        if kind == MotionKind::Inclusive {
            end_index += 1;
        }
        self.apply_operator_to(start_index..end_index, false);
    }

    /// Where `motion` repeated `count` times would put the cursor.
    /// `explicit_count` is the count as typed (for `G`, where "no count"
    /// means "last line").
    fn motion_target(
        &self,
        motion: Motion,
        count: usize,
        explicit_count: Option<usize>,
    ) -> (Position, MotionKind) {
        let buffer = &self.buffer;
        let cursor = self.cursor;
        let last_line = buffer.line_count().saturating_sub(1);
        let index = cursor.to_index(buffer);
        let line_at = |line: usize| Position::new(line, self.desired_column);

        match motion {
            Motion::Left => (
                Position::new(cursor.line, cursor.column.saturating_sub(count)),
                MotionKind::Exclusive,
            ),
            Motion::Right => (
                Position::new(cursor.line, cursor.column + count),
                MotionKind::Exclusive,
            ),
            Motion::Up => (
                line_at(cursor.line.saturating_sub(count)),
                MotionKind::Linewise,
            ),
            Motion::Down => (
                line_at((cursor.line + count).min(last_line)),
                MotionKind::Linewise,
            ),
            Motion::WordStart => {
                let mut target = index;
                for _ in 0..count {
                    target = motion::next_word_start(buffer, target);
                }
                (Position::from_index(target, buffer), MotionKind::Exclusive)
            }
            Motion::WordBack => {
                let mut target = index;
                for _ in 0..count {
                    target = motion::previous_word_start(buffer, target);
                }
                (Position::from_index(target, buffer), MotionKind::Exclusive)
            }
            Motion::WordEnd => {
                let mut target = index;
                for _ in 0..count {
                    target = motion::word_end(buffer, target);
                }
                (Position::from_index(target, buffer), MotionKind::Inclusive)
            }
            Motion::LineStart => (Position::new(cursor.line, 0), MotionKind::Exclusive),
            Motion::FirstNonBlank => (
                Position::new(cursor.line, motion::first_non_blank(buffer, cursor.line)),
                MotionKind::Exclusive,
            ),
            Motion::LineEnd => {
                let line = (cursor.line + count - 1).min(last_line);
                let length = buffer.line_len(line);
                (
                    Position::new(line, length.saturating_sub(1)),
                    MotionKind::Inclusive,
                )
            }
            Motion::FileStart | Motion::FileEnd => {
                let line = match (motion, explicit_count) {
                    (_, Some(n)) => n.saturating_sub(1).min(last_line),
                    (Motion::FileStart, None) => 0,
                    _ => last_line,
                };
                (
                    Position::new(line, motion::first_non_blank(buffer, line)),
                    MotionKind::Linewise,
                )
            }
            Motion::HalfPageDown | Motion::HalfPageUp | Motion::PageDown | Motion::PageUp => {
                let step = match motion {
                    Motion::HalfPageDown | Motion::HalfPageUp => self.viewport_lines / 2,
                    _ => self.viewport_lines,
                }
                .max(1);
                let line = match motion {
                    Motion::HalfPageDown | Motion::PageDown => (cursor.line + step).min(last_line),
                    _ => cursor.line.saturating_sub(step),
                };
                (line_at(line), MotionKind::Linewise)
            }
            Motion::SearchNext | Motion::SearchPrevious => {
                let forward = motion == Motion::SearchNext;
                let target = self
                    .last_search
                    .as_deref()
                    .and_then(|needle| self.find(needle, index, forward))
                    .unwrap_or(index);
                (Position::from_index(target, buffer), MotionKind::Exclusive)
            }
        }
    }

    /// Moves the cursor after a plain motion.
    fn move_to(&mut self, target: Position, motion: Motion) {
        self.cursor = target;
        self.clamp_cursor();
        // Vertical moves keep the remembered column; others update it.
        let vertical = matches!(
            motion,
            Motion::Up
                | Motion::Down
                | Motion::HalfPageDown
                | Motion::HalfPageUp
                | Motion::PageDown
                | Motion::PageUp
        );
        if motion == Motion::LineEnd {
            self.desired_column = usize::MAX; // Stay at line ends.
        } else if !vertical {
            self.desired_column = self.cursor.column;
        }
        if matches!(motion, Motion::SearchNext | Motion::SearchPrevious)
            && self.last_search.is_none()
        {
            self.message = Some("No previous search".into());
        }
    }

    /// Sets an operator and immediately runs a motion (`D` = `d$`).
    fn operator_then_motion(&mut self, operator: Operator, motion: Motion) {
        self.operator = Some(operator);
        self.run_motion(motion);
    }

    /// The char range `count` chars from the cursor on its line (for `x`).
    fn cursor_char_range(&self, count: usize) -> std::ops::Range<usize> {
        let start = self.cursor.to_index(&self.buffer);
        let line_end =
            self.buffer.line_start(self.cursor.line) + self.buffer.line_len(self.cursor.line);
        start..(start + count).min(line_end)
    }

    /// Applies the pending operator to a char range.
    fn apply_operator_to(&mut self, range: std::ops::Range<usize>, linewise: bool) {
        let Some(operator) = self.operator.take() else {
            return;
        };
        self.reset_pending();
        if range.is_empty() && operator != Operator::Change {
            return;
        }
        let text = self.buffer.slice(range.start, range.end);
        self.store_register(text, linewise);
        match operator {
            Operator::Yank => {
                self.cursor = Position::from_index(range.start, &self.buffer);
            }
            Operator::Delete | Operator::Change => {
                self.checkpoint();
                self.buffer.remove(range.start, range.end);
                self.cursor = Position::from_index(range.start, &self.buffer);
                if operator == Operator::Change {
                    self.mode = Mode::Insert;
                }
            }
        }
        self.clamp_cursor();
        self.desired_column = self.cursor.column;
    }

    /// Applies an operator to whole lines `first..=last`.
    fn apply_linewise(&mut self, operator: Operator, first: usize, last: usize) {
        self.reset_pending();
        let line_count = self.buffer.line_count();
        let start = self.buffer.line_start(first);
        let end = self.buffer.line_start(last + 1);
        let mut text = self.buffer.slice(start, end);
        if !text.ends_with('\n') {
            text.push('\n');
        }
        self.store_register(text, true);

        match operator {
            Operator::Yank => {
                self.cursor = Position::new(first, self.cursor.column);
            }
            Operator::Delete => {
                self.checkpoint();
                // Deleting the last lines also removes the line break before
                // them, so no empty line is left behind.
                let (start, end) = if last + 1 >= line_count && first > 0 {
                    (start - 1, self.buffer.len_chars())
                } else {
                    (start, end)
                };
                self.buffer.remove(start, end);
                let line = first.min(self.buffer.line_count() - 1);
                self.cursor = Position::new(line, motion::first_non_blank(&self.buffer, line));
            }
            Operator::Change => {
                self.checkpoint();
                // Keep one line, with the first line's indentation.
                let indentation = motion::indentation(&self.buffer, first);
                let content_end = self.buffer.line_start(last) + self.buffer.line_len(last);
                self.buffer.remove(start, content_end);
                self.buffer.insert(start, &indentation);
                self.cursor = Position::new(first, indentation.chars().count());
                self.mode = Mode::Insert;
            }
        }
        self.clamp_cursor();
        self.desired_column = self.cursor.column;
    }

    /// Remembers yanked/deleted text and offers it to the system clipboard.
    fn store_register(&mut self, text: String, linewise: bool) {
        self.events.push(EditorEvent::CopyToClipboard(text.clone()));
        self.register = Register { text, linewise };
    }

    /// `p` / `P`: pastes the register `count` times.
    fn paste_register(&mut self, after: bool, count: usize) {
        if self.register.text.is_empty() {
            return;
        }
        self.checkpoint();
        let text = self.register.text.repeat(count);
        if self.register.linewise {
            let line = if after {
                self.cursor.line + 1
            } else {
                self.cursor.line
            };
            let mut insert_at = self.buffer.line_start(line);
            let mut text = text;
            // Pasting below the last line: start a new line first.
            if line >= self.buffer.line_count() {
                insert_at = self.buffer.len_chars();
                text = format!("\n{}", text.trim_end_matches('\n'));
            }
            self.buffer.insert(insert_at, &text);
            let line = line.min(self.buffer.line_count() - 1);
            self.cursor = Position::new(line, motion::first_non_blank(&self.buffer, line));
        } else {
            let mut index = self.cursor.to_index(&self.buffer);
            if after && self.buffer.line_len(self.cursor.line) > 0 {
                index += 1;
            }
            self.buffer.insert(index, &text);
            let end = index + text.chars().count();
            self.cursor = Position::from_index(end.saturating_sub(1), &self.buffer);
        }
        self.clamp_cursor();
        self.desired_column = self.cursor.column;
    }

    /// `J`: joins the next line onto this one with a single space.
    fn join_lines(&mut self) {
        let line = self.cursor.line;
        if line + 1 >= self.buffer.line_count() {
            return;
        }
        self.checkpoint();
        let line_end = self.buffer.line_start(line) + self.buffer.line_len(line);
        let next_start = self.buffer.line_start(line + 1);
        let next_content = next_start + motion::first_non_blank(&self.buffer, line + 1);
        self.buffer.remove(line_end, next_content);
        self.buffer.insert(line_end, " ");
        self.cursor = Position::from_index(line_end, &self.buffer);
    }

    /// Starts Insert mode at `column` of the current line.
    fn enter_insert(&mut self, column: usize) {
        self.reset_pending();
        self.checkpoint();
        self.mode = Mode::Insert;
        self.cursor.column = column;
    }

    /// `o` / `O`: opens a new line below / above, with matching indentation.
    fn open_line(&mut self, below: bool) {
        self.reset_pending();
        self.checkpoint();
        let line = self.cursor.line;
        let indentation = motion::indentation(&self.buffer, line);
        if below {
            let end = self.buffer.line_start(line) + self.buffer.line_len(line);
            self.buffer.insert(end, &format!("\n{indentation}"));
            self.cursor = Position::new(line + 1, indentation.chars().count());
        } else {
            let start = self.buffer.line_start(line);
            self.buffer.insert(start, &format!("{indentation}\n"));
            self.cursor = Position::new(line, indentation.chars().count());
        }
        self.mode = Mode::Insert;
    }

    fn enter_visual(&mut self, mode: Mode) {
        self.reset_pending();
        self.anchor = self.cursor;
        self.mode = mode;
    }

    fn enter_command_line(&mut self, kind: CommandKind) {
        self.reset_pending();
        self.command_line = LineEdit::default();
        self.mode = Mode::CommandLine(kind);
    }

    // ----- Insert mode ----------------------------------------------------------

    fn insert_key(&mut self, press: KeyPress) -> bool {
        match press.key {
            Key::Escape => {
                self.mode = Mode::Normal;
                // Vim steps back onto the last typed char.
                self.cursor.column = self.cursor.column.saturating_sub(1);
                self.clamp_cursor();
            }
            Key::Char(ch) if !press.ctrl => self.insert_text(&ch.to_string()),
            Key::Enter => {
                let indentation = motion::indentation(&self.buffer, self.cursor.line);
                self.insert_text(&format!("\n{indentation}"));
            }
            Key::Tab => {
                let unit = self.indent_unit.clone();
                self.insert_text(&unit);
            }
            Key::Backspace => {
                let index = self.cursor.to_index(&self.buffer);
                if index > 0 {
                    // Removing a line break joins with the previous line.
                    let start = if self.buffer.char_at(index - 1) == Some('\n')
                        && index >= 2
                        && self.buffer.char_at(index - 2) == Some('\r')
                    {
                        index - 2
                    } else {
                        index - 1
                    };
                    self.buffer.remove(start, index);
                    self.cursor = Position::from_index(start, &self.buffer);
                }
            }
            Key::Delete => {
                let index = self.cursor.to_index(&self.buffer);
                self.buffer.remove(index, index + 1);
            }
            Key::Left => self.cursor.column = self.cursor.column.saturating_sub(1),
            Key::Right => self.cursor.column += 1,
            Key::Up => self.cursor.line = self.cursor.line.saturating_sub(1),
            Key::Down => self.cursor.line += 1,
            Key::Home => self.cursor.column = 0,
            Key::End => self.cursor.column = self.buffer.line_len(self.cursor.line),
            _ => return false,
        }
        self.clamp_cursor();
        self.desired_column = self.cursor.column;
        true
    }

    /// Types `text` at the cursor (Insert mode).
    fn insert_text(&mut self, text: &str) {
        let index = self.cursor.to_index(&self.buffer);
        self.buffer.insert(index, text);
        self.cursor = Position::from_index(index + text.chars().count(), &self.buffer);
    }

    // ----- Visual mode ----------------------------------------------------------

    fn visual_key(&mut self, press: KeyPress) -> bool {
        if !press.ctrl
            && let Key::Char(ch @ ('d' | 'x' | 'y' | 'c' | 'o' | 'v' | 'V')) = press.key
        {
            match ch {
                'o' => std::mem::swap(&mut self.anchor, &mut self.cursor),
                'v' | 'V' => {
                    let mode = if ch == 'v' {
                        Mode::Visual
                    } else {
                        Mode::VisualLine
                    };
                    // The same key again leaves Visual mode; the other switches.
                    self.mode = if self.mode == mode {
                        Mode::Normal
                    } else {
                        mode
                    };
                }
                _ => {
                    let operator = match ch {
                        'y' => Operator::Yank,
                        'c' => Operator::Change,
                        _ => Operator::Delete,
                    };
                    self.apply_to_selection(operator);
                }
            }
            return true;
        }
        if press.key == Key::Escape {
            self.mode = Mode::Normal;
            self.reset_pending();
            self.clamp_cursor();
            return true;
        }
        // Everything else (motions, counts) works as in Normal mode, moving
        // the cursor end of the selection.
        let handled = self.normal_key(press);
        if self.mode == Mode::Normal {
            self.mode = Mode::Visual;
        }
        handled
    }

    /// Runs an operator on the Visual selection, then returns to Normal.
    fn apply_to_selection(&mut self, operator: Operator) {
        let Some(selection) = self.selection() else {
            return;
        };
        self.mode = Mode::Normal;
        if selection.linewise {
            self.apply_linewise(operator, selection.start.line, selection.end.line);
        } else {
            let start = selection.start.to_index(&self.buffer);
            let end = (selection.end.to_index(&self.buffer) + 1).min(self.buffer.len_chars());
            self.operator = Some(operator);
            self.apply_operator_to(start..end, false);
        }
    }

    // ----- Command line ---------------------------------------------------------

    fn command_line_key(&mut self, kind: CommandKind, press: KeyPress) -> bool {
        let by_word = press.ctrl || press.alt;
        match press.key {
            Key::Escape => self.mode = self.base_mode(),
            Key::Enter => {
                self.mode = self.base_mode();
                let input = std::mem::take(&mut self.command_line).text().to_string();
                match kind {
                    CommandKind::Command => self.run_command(input.trim()),
                    // VS Code's find selects the match.
                    CommandKind::Search if self.keymap == Keymap::VsCode => {
                        if !input.is_empty() {
                            self.last_search = Some(input);
                            self.find_next(true);
                        }
                    }
                    CommandKind::Search => self.search(input),
                }
            }
            Key::Backspace => {
                if self.command_line.text().is_empty() {
                    self.mode = self.base_mode();
                }
                self.command_line.backspace(by_word);
            }
            Key::Delete => self.command_line.delete(by_word),
            Key::Left => self.command_line.move_left(by_word),
            Key::Right => self.command_line.move_right(by_word),
            Key::Home => self.command_line.move_to_start(),
            Key::End => self.command_line.move_to_end(),
            Key::Char('u') if press.ctrl => self.command_line.delete_to_start(),
            Key::Char('w') if press.ctrl => self.command_line.backspace(true),
            Key::Char(ch) if !press.ctrl => self.command_line.insert(ch.encode_utf8(&mut [0; 4])),
            _ => {}
        }
        true
    }

    /// Runs a `:` command.
    fn run_command(&mut self, command: &str) {
        match command {
            "" => {}
            "w" => {
                self.save();
            }
            "q" => {
                if self.buffer.is_modified() {
                    self.message = Some("No write since last change (add ! to override)".into());
                } else {
                    self.events.push(EditorEvent::Close);
                }
            }
            "q!" => self.events.push(EditorEvent::Close),
            "wq" | "x" => {
                if self.save() {
                    self.events.push(EditorEvent::Close);
                }
            }
            line if line.chars().all(|ch| ch.is_ascii_digit()) => {
                let line: usize = line.parse().unwrap_or(1);
                let last = self.buffer.line_count().saturating_sub(1);
                let line = line.saturating_sub(1).min(last);
                self.cursor = Position::new(line, motion::first_non_blank(&self.buffer, line));
                self.desired_column = self.cursor.column;
                self.selection_anchor = None;
            }
            other => self.message = Some(format!("Not an editor command: {other}")),
        }
    }

    /// `/text`: jumps to the next occurrence of `text`.
    fn search(&mut self, needle: String) {
        if needle.is_empty() {
            return;
        }
        self.last_search = Some(needle);
        self.run_motion(Motion::SearchNext);
    }

    /// The char index of the next (or previous) occurrence of `needle`
    /// after (or before) char `from`, wrapping around the file.
    fn find(&self, needle: &str, from: usize, forward: bool) -> Option<usize> {
        let text = self.buffer.to_text();
        let from_byte = self
            .buffer
            .rope()
            .char_to_byte(from.min(self.buffer.len_chars()));
        let found_byte = if forward {
            let start = (from_byte + 1).min(text.len());
            text.get(start..)
                .and_then(|rest| rest.find(needle))
                .map(|offset| start + offset)
                .or_else(|| text.find(needle))
        } else {
            text.get(..from_byte)
                .and_then(|before| before.rfind(needle))
                .or_else(|| text.rfind(needle))
        };
        let found = found_byte.map(|byte| self.buffer.rope().byte_to_char(byte));
        if found.is_none() {
            // Can't set the message here (&self); the caller sees no move.
            log::debug!("pattern not found: {needle}");
        }
        found
    }

    // ----- Undo -----------------------------------------------------------------

    /// The mode the keymap rests in: Normal for Vim, Insert (always typing)
    /// for VS Code.
    fn base_mode(&self) -> Mode {
        match self.keymap {
            Keymap::Vim => Mode::Normal,
            Keymap::VsCode => Mode::Insert,
        }
    }

    /// Saves the current state so the next change can be undone.
    fn checkpoint(&mut self) {
        self.undo_stack.push(Snapshot {
            text: self.buffer.rope().clone(),
            cursor: self.cursor,
        });
        if self.undo_stack.len() > UNDO_LIMIT {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
    }

    /// Undoes the last change.
    pub fn undo(&mut self) {
        self.selection_anchor = None;
        self.last_edit = None;
        let Some(snapshot) = self.undo_stack.pop() else {
            self.message = Some("Already at oldest change".into());
            return;
        };
        self.redo_stack.push(Snapshot {
            text: self.buffer.rope().clone(),
            cursor: self.cursor,
        });
        self.buffer.set_rope(snapshot.text);
        self.cursor = snapshot.cursor;
        self.clamp_cursor();
    }

    /// Redoes the last undone change.
    pub fn redo(&mut self) {
        self.selection_anchor = None;
        self.last_edit = None;
        let Some(snapshot) = self.redo_stack.pop() else {
            self.message = Some("Already at newest change".into());
            return;
        };
        self.undo_stack.push(Snapshot {
            text: self.buffer.rope().clone(),
            cursor: self.cursor,
        });
        self.buffer.set_rope(snapshot.text);
        self.cursor = snapshot.cursor;
        self.clamp_cursor();
    }

    // ----- Helpers --------------------------------------------------------------

    /// Takes the typed count (default 1).
    fn take_count(&mut self) -> usize {
        self.count.take().unwrap_or(1).max(1)
    }

    /// Forgets any half-typed command.
    fn reset_pending(&mut self) {
        self.count = None;
        self.operator = None;
        self.prefix = None;
    }

    fn char_under_cursor(&self) -> Option<char> {
        if self.cursor.column >= self.buffer.line_len(self.cursor.line) {
            return None;
        }
        self.buffer.char_at(self.cursor.to_index(&self.buffer))
    }

    /// Keeps the cursor inside the text. In Normal and Visual modes it sits
    /// *on* a char (so at most the last one); in Insert mode it may also sit
    /// just after the last char.
    fn clamp_cursor(&mut self) {
        let last_line = self.buffer.line_count().saturating_sub(1);
        self.cursor.line = self.cursor.line.min(last_line);
        let length = self.buffer.line_len(self.cursor.line);
        let max_column = match self.mode {
            Mode::Insert => length,
            _ => length.saturating_sub(1),
        };
        self.cursor.column = self.cursor.column.min(max_column);
    }
}

/// The motion a plain key performs, if any.
fn motion_for_key(key: Key) -> Option<Motion> {
    Some(match key {
        Key::Char('h') | Key::Left => Motion::Left,
        Key::Char('l') | Key::Right => Motion::Right,
        Key::Char('k') | Key::Up => Motion::Up,
        Key::Char('j') | Key::Down => Motion::Down,
        Key::Char('w') => Motion::WordStart,
        Key::Char('b') => Motion::WordBack,
        Key::Char('e') => Motion::WordEnd,
        Key::Char('0') | Key::Home => Motion::LineStart,
        Key::Char('^') => Motion::FirstNonBlank,
        Key::Char('$') | Key::End => Motion::LineEnd,
        Key::Char('G') => Motion::FileEnd,
        Key::Char('n') => Motion::SearchNext,
        Key::Char('N') => Motion::SearchPrevious,
        Key::PageDown => Motion::PageDown,
        Key::PageUp => Motion::PageUp,
        _ => return None,
    })
}

/// Two positions in text order.
fn ordered(a: Position, b: Position) -> (Position, Position) {
    if a <= b { (a, b) } else { (b, a) }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An editor on `text`.
    fn editor(text: &str) -> Editor {
        Editor::new(Buffer::from_text(text, "test.txt"))
    }

    /// Types a sequence of plain keys; `\x1b` is Escape, `\n` is Enter.
    fn keys(editor: &mut Editor, input: &str) {
        for ch in input.chars() {
            let key = match ch {
                '\x1b' => Key::Escape,
                '\n' => Key::Enter,
                ch => Key::Char(ch),
            };
            editor.handle_key(KeyPress::plain(key));
        }
    }

    fn text(editor: &Editor) -> String {
        editor.buffer().to_text()
    }

    #[test]
    fn insert_and_escape() {
        let mut e = editor("world");
        keys(&mut e, "ihello \x1b");
        assert_eq!(text(&e), "hello world");
        assert_eq!(e.mode(), Mode::Normal);
        assert_eq!(e.cursor(), Position::new(0, 5));
    }

    #[test]
    fn delete_word_and_line_with_counts() {
        let mut e = editor("one two three\nfour\nfive\nsix");
        keys(&mut e, "dw");
        assert_eq!(text(&e), "two three\nfour\nfive\nsix");
        keys(&mut e, "j2dd");
        assert_eq!(text(&e), "two three\nsix");
    }

    #[test]
    fn change_word_keeps_the_following_space() {
        let mut e = editor("foo bar");
        keys(&mut e, "cwbaz\x1b");
        assert_eq!(text(&e), "baz bar");
    }

    #[test]
    fn yank_and_paste_lines() {
        let mut e = editor("a\nb");
        keys(&mut e, "yyjp");
        // Pasted below the last line; the file had no final newline and
        // still doesn't, as in Vim.
        assert_eq!(text(&e), "a\nb\na");
        assert_eq!(e.cursor().line, 2);
    }

    #[test]
    fn undo_and_redo() {
        let mut e = editor("abc");
        keys(&mut e, "x");
        assert_eq!(text(&e), "bc");
        keys(&mut e, "u");
        assert_eq!(text(&e), "abc");
        e.handle_key(KeyPress::ctrl(Key::Char('r')));
        assert_eq!(text(&e), "bc");
    }

    #[test]
    fn visual_delete() {
        let mut e = editor("hello world");
        keys(&mut e, "wvld");
        assert_eq!(text(&e), "hello rld");
    }

    #[test]
    fn open_line_keeps_indentation() {
        let mut e = editor("    if x {");
        keys(&mut e, "oy\x1b");
        assert_eq!(text(&e), "    if x {\n    y");
    }

    #[test]
    fn goto_line_search_and_last_line() {
        let mut e = editor("a\nfoo\nb\nfoo");
        keys(&mut e, "/foo\n");
        assert_eq!(e.cursor().line, 1);
        keys(&mut e, "n");
        assert_eq!(e.cursor().line, 3);
        keys(&mut e, "gg");
        assert_eq!(e.cursor().line, 0);
        keys(&mut e, "G");
        assert_eq!(e.cursor().line, 3);
        keys(&mut e, ":2\n");
        assert_eq!(e.cursor().line, 1);
    }

    #[test]
    fn quit_refuses_unsaved_changes() {
        let mut e = editor("a");
        keys(&mut e, "x:q\n");
        assert!(
            e.take_events()
                .iter()
                .all(|event| *event != EditorEvent::Close)
        );
        assert!(e.message().unwrap().contains("No write"));
        keys(&mut e, ":q!\n");
        assert!(e.take_events().contains(&EditorEvent::Close));
    }

    #[test]
    fn save_writes_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("f.txt");
        std::fs::write(&path, "abc").unwrap();
        let mut e = Editor::new(Buffer::open(&path).unwrap());
        keys(&mut e, "x:w\n");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "bc");
        assert!(!e.buffer().is_modified());
    }
}
