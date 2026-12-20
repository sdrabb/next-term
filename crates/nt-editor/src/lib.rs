//! Text editing for next-term.
//!
//! - [`buffer`]: a file's text (a rope), loading and saving.
//! - [`motion`]: cursor positions and word motions.
//! - [`editor`]: the Vim-style modal editor (keys in, text changes out).
//! - [`diff`]: comparing the buffer with the file's version in git.
//!
//! No UI code lives here: the app draws the editor's state and forwards
//! keystrokes, so all editing behaviour is covered by unit tests.

pub mod buffer;
pub mod diff;
pub mod editor;
pub mod motion;

pub use buffer::Buffer;
pub use diff::{ChangeHunk, DiffRow, DiffRowKind, LineChanges, LineStatus, diff_rows, git_head_text};
pub use editor::{CommandKind, Editor, EditorEvent, Key, KeyPress, Keymap, Mode, Selection};
pub use motion::Position;
