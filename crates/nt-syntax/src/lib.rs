//! Syntax highlighting for next-term, built on tree-sitter.
//!
//! - [`languages`]: supported languages (Yocto/BitBake included) and how a
//!   file's language is recognised.
//! - [`highlight`]: turning text into spans labelled with a
//!   [`HighlightKind`]; the UI chooses the colours.
//! - `log`: logs (journalctl, syslog, dmesg, BitBake), line by line.
//!
//! No UI code lives here.

pub mod highlight;
pub mod languages;
mod links;
mod log;
mod zim;

pub use highlight::{
    HighlightKind, HighlightSpan, LineSpan, MAX_HIGHLIGHT_BYTES, SyntaxSet, spans_by_line,
};
pub use links::link_at;
pub use log::log_line;
pub use languages::{LANGUAGES, LanguageSpec, by_name, detect, detect_with_text};
