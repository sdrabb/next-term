//! Project files for next-term.
//!
//! - [`file_tree`]: the sidebar's file tree, read lazily, honouring
//!   `.gitignore`.
//!
//! Later milestones add fuzzy file finding, project-wide search and git
//! status here (see docs/DESIGN.md). No UI code lives in this crate.

pub mod file_tree;

pub use file_tree::{Entry, EntryKind, FileTree};
