//! Text editing for next-term.
//!
//! - [`buffer`]: a file's text (a rope), loading and saving.
//! - [`motion`]: cursor positions and word motions.
//! - [`editor`]: the Vim-style modal editor (keys in, text changes out).
//! - [`line_edit`]: one line being typed (a search, a command), with a cursor.
//! - [`diff`]: comparing the buffer with the file's version in git.
//!
//! No UI code lives here: the app draws the editor's state and forwards
//! keystrokes, so all editing behaviour is covered by unit tests.

pub mod buffer;
pub mod diff;
pub mod editor;
pub mod line_edit;
pub mod motion;
mod reload;
mod words;

pub use buffer::Buffer;
pub use diff::{ChangeHunk, DiffRow, DiffRowKind, LineChanges, LineStatus, diff_rows, git_head_text};
pub use editor::{CommandKind, Editor, EditorEvent, Key, KeyPress, Keymap, Mode, Selection};
pub use line_edit::LineEdit;
pub use motion::Position;
pub use words::ChangedWords;
pub use reload::{DiskStamp, LineShift, Reload};
