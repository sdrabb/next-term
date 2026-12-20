//! Pane layout for next-term: how a window is divided into panes.
//!
//! - [`pane_tree`]: the split layout of one tab (a tree of splits).
//! - [`tabs`]: a window's tabs, focus, and "maximise".
//! - [`views`]: the Terminals and Code views (F8 switches), each with tabs.
//!
//! This crate is plain data and logic, with no UI code: the app renders the
//! layout and calls these methods in response to shortcuts. Keeping it
//! separate means every layout rule is covered by fast unit tests.

pub mod pane_tree;
pub mod tabs;
pub mod views;

pub use pane_tree::{Axis, Direction, Node, PaneId, PaneTree, Rect, Split};
pub use tabs::{RESIZE_STEP, Tab, Tabs};
pub use views::{ViewKind, Views};
