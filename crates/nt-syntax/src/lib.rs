//! Syntax highlighting for next-term, built on tree-sitter.
//!
//! - [`languages`]: supported languages (Yocto/BitBake included) and how a
//!   file's language is recognised.
//! - [`highlight`]: turning text into spans labelled with a
//!   [`HighlightKind`]; the UI chooses the colours.
//!
//! No UI code lives here.

pub mod highlight;
pub mod languages;

pub use highlight::{
    HighlightKind, HighlightSpan, LineSpan, MAX_HIGHLIGHT_BYTES, SyntaxSet, spans_by_line,
};
pub use languages::{LANGUAGES, LanguageSpec, by_name, detect};
