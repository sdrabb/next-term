//! Terminal sessions for next-term.
//!
//! This crate runs a program (usually the user's shell, or an AI agent CLI)
//! inside a pseudo-terminal (PTY) and keeps track of what its screen looks
//! like. It knows nothing about windows or drawing: the UI asks it for a
//! [`Snapshot`] of the screen and draws that, and sends keystrokes back in.
//!
//! The heavy lifting (escape-sequence parsing, the character grid,
//! scrollback, PTY I/O) is done by `alacritty_terminal`, the core of the
//! Alacritty terminal. This crate wraps it in a small API that the rest of
//! next-term can depend on without knowing Alacritty's types.
//!
//! Modules:
//! - [`terminal`]: start a session, write input, resize, read events.
//! - [`snapshot`]: a plain copy of the visible screen, ready to draw.
//! - [`colors`]: the colour theme and how terminal colours map to RGB.
//! - [`input`]: turn keystrokes into the bytes a terminal program expects.
//! - [`process`]: which folder the program in a terminal is in.

pub mod colors;
pub mod input;
pub mod process;
pub mod snapshot;
pub mod terminal;

pub use colors::{Rgb, Theme};
pub use input::{KeyInput, KeyModes, encode_key};
pub use snapshot::{CellSnapshot, CellStyle, CursorShape, CursorSnapshot, Snapshot};
pub use terminal::{
    CellPosition, SelectionKind, Terminal, TerminalEvent, TerminalEvents, TerminalOptions,
    TerminalSize,
};
