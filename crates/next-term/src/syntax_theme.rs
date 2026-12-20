//! Colours for syntax highlighting and diffs in the editor.
//!
//! `nt_syntax` labels text with a [`HighlightKind`]; this module decides
//! what each kind looks like. The palette matches the terminal theme
//! (`nt_terminal::Theme`) and the window chrome (`chrome.rs`).

use gpui::{Rgba, rgb};
use nt_syntax::HighlightKind;

/// Default text colour.
pub fn text() -> Rgba {
    rgb(0xcdd6f4)
}

/// Line numbers.
pub fn line_number() -> Rgba {
    rgb(0x6c7086)
}

/// The cursor line's number.
pub fn current_line_number() -> Rgba {
    rgb(0xcdd6f4)
}

/// Background of the cursor line.
pub fn current_line() -> Rgba {
    rgb(0x2a2b3d)
}

/// Background of selected text.
pub fn selection() -> Rgba {
    rgb(0x45475a)
}

/// Whitespace marks (`·` and `→`): visible, but quieter than comments.
pub fn whitespace() -> Rgba {
    rgb(0x45475a)
}

/// The block/bar cursor.
pub fn cursor() -> Rgba {
    rgb(0xf5e0dc)
}

/// Gutter mark and diff-view sign for added lines.
pub fn added() -> Rgba {
    rgb(0xa6e3a1)
}

/// Gutter mark for modified lines.
pub fn modified() -> Rgba {
    rgb(0x89b4fa)
}

/// Gutter mark and diff-view sign for removed lines.
pub fn removed() -> Rgba {
    rgb(0xf38ba8)
}

/// Background of added lines in the diff view.
pub fn added_background() -> Rgba {
    rgb(0x2b3b33)
}

/// Background of removed lines in the diff view.
pub fn removed_background() -> Rgba {
    rgb(0x3e2a36)
}

/// The colour for a kind of syntax.
pub fn color(kind: HighlightKind) -> Rgba {
    rgb(match kind {
        HighlightKind::Keyword => 0xcba6f7,
        HighlightKind::Function => 0x89b4fa,
        HighlightKind::Macro => 0xf5c2e7,
        HighlightKind::Type => 0xf9e2af,
        HighlightKind::String => 0xa6e3a1,
        HighlightKind::StringSpecial | HighlightKind::Escape => 0xf5c2e7,
        HighlightKind::Number | HighlightKind::Constant => 0xfab387,
        HighlightKind::Comment => 0x7f849c,
        HighlightKind::Property => 0xb4befe,
        HighlightKind::Parameter => 0xeba0ac,
        HighlightKind::BuiltinVariable => 0xf38ba8,
        HighlightKind::Module => 0xb4befe,
        HighlightKind::Attribute => 0xf9e2af,
        HighlightKind::Tag => 0x89b4fa,
        HighlightKind::Label => 0x74c7ec,
        HighlightKind::Operator => 0x89dceb,
        HighlightKind::Punctuation => 0x9399b2,
        HighlightKind::Heading => 0x89b4fa,
        HighlightKind::Link => 0x74c7ec,
        HighlightKind::DiffAdded => 0xa6e3a1,
        HighlightKind::DiffRemoved => 0xf38ba8,
    })
}
