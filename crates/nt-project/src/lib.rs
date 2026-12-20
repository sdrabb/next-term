//! Project files for next-term.
//!
//! - [`file_tree`]: the sidebar's file tree, read lazily, honouring
//!   `.gitignore`.
//! - [`text_file`]: reading a file for the viewer.
//!
//! Later milestones add fuzzy file finding, project-wide search and git
//! status here (see docs/DESIGN.md). No UI code lives in this crate.

pub mod file_tree;
pub mod text_file;

pub use file_tree::{Entry, EntryKind, FileTree};
pub use text_file::TextFile;
