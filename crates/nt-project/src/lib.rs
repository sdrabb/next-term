//! Project files for next-term.
//!
//! - [`file_tree`]: the sidebar's file tree, read lazily, honouring
//!   `.gitignore`.
//! - [`files`]: every file of a project, for the file finder (`SPC p f`).
//! - [`fuzzy`]: fuzzy matching and ranking (file finder, buffer list...).
//! - [`search`]: project-wide text search (`SPC /`).
//! - [`root`]: finding the project a folder belongs to.
//! - [`git_status`]: which files changed (`git status`), for the tree.
//!
//! No UI code lives in this crate.

pub mod file_ops;
pub mod file_tree;
pub mod files;
pub mod fuzzy;
pub mod path_filter;
pub mod git_status;
pub mod root;
pub mod search;
pub mod todo;

pub use file_tree::{Entry, EntryKind, FileTree};
pub use files::list_files;
pub use fuzzy::{FuzzyMatch, fuzzy_filter};
pub use path_filter::PathFilter;
pub use git_status::{FileStatus, GitStatus};
pub use root::project_root_of;
pub use search::{SearchMatch, SearchResults, build_query, search_project};
