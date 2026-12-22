//! Syntax highlighting for next-term, built on tree-sitter.
//!
//! - [`languages`]: supported languages (Yocto/BitBake included) and how a
//!   file's language is recognised.
//! - [`highlight`]: turning text into spans labelled with a
//!   [`HighlightKind`]; the UI chooses the colours.
//! - `more`: the languages without a tree-sitter grammar here, by patterns.
//! - `asm`: assembly, line by line.
//! - `log`: logs (journalctl, syslog, dmesg, BitBake), line by line.
//!
//! No UI code lives here.

mod asm;
pub mod highlight;
pub mod languages;
mod file_refs;
mod links;
mod log;
mod more;
mod zim;

pub use highlight::{
    HighlightKind, HighlightSpan, LineSpan, MAX_HIGHLIGHT_BYTES, SyntaxSet, spans_by_line,
};
pub use file_refs::{FileRef, file_ref_at};
pub use links::link_at;
pub use log::log_line;
pub use languages::{LANGUAGES, LanguageSpec, by_name, detect, detect_with_text, line_comment};
