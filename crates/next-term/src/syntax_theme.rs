//! Colours for the editor: syntax highlighting, gutter and diffs.
//!
//! `nt_syntax` labels text with a [`HighlightKind`]; this module decides
//! what each kind looks like, using the active theme's colours
//! (`nt_theme::current()`).

use gpui::{Rgba, rgb};
use nt_syntax::HighlightKind;

/// The active theme's colours.
fn theme() -> &'static nt_theme::Theme {
    nt_theme::current()
}

/// Default text colour.
pub fn text() -> Rgba {
    rgb(theme().ui.text)
}

/// Line numbers.
pub fn line_number() -> Rgba {
    rgb(theme().ui.muted)
}

/// The cursor line's number.
pub fn current_line_number() -> Rgba {
    rgb(theme().ui.text)
}

/// Background of the cursor line.
pub fn current_line() -> Rgba {
    rgb(theme().ui.current_line)
}

/// Background of selected text.
pub fn selection() -> Rgba {
    rgb(theme().ui.overlay)
}

/// Whitespace marks (`·` and `→`): visible, but quieter than comments.
pub fn whitespace() -> Rgba {
    rgb(theme().ui.overlay)
}

/// The block/bar cursor.
pub fn cursor() -> Rgba {
    rgb(theme().ui.cursor)
}

/// Gutter mark and diff-view sign for added lines.
pub fn added() -> Rgba {
    rgb(theme().status.added)
}

/// Gutter mark for modified lines.
pub fn modified() -> Rgba {
    rgb(theme().status.modified)
}

/// Gutter mark and diff-view sign for removed lines.
pub fn removed() -> Rgba {
    rgb(theme().status.removed)
}

/// Background of added lines in the diff view.
pub fn added_background() -> Rgba {
    rgb(theme().added_background())
}

/// Background of removed lines in the diff view.
pub fn removed_background() -> Rgba {
    rgb(theme().removed_background())
}

/// The colour for a kind of syntax.
pub fn color(kind: HighlightKind) -> Rgba {
    rgb(color_hex(kind))
}

/// The same, as `0xRRGGBB`.
pub fn color_hex(kind: HighlightKind) -> u32 {
    let syntax = &theme().syntax;
    match kind {
        HighlightKind::Keyword => syntax.keyword,
        HighlightKind::Function => syntax.function,
        HighlightKind::Macro | HighlightKind::StringSpecial | HighlightKind::Escape => {
            syntax.special
        }
        HighlightKind::Type | HighlightKind::Attribute => syntax.type_,
        HighlightKind::String => syntax.string,
        HighlightKind::Number | HighlightKind::Constant => syntax.constant,
        HighlightKind::Comment => syntax.comment,
        HighlightKind::Property
        | HighlightKind::Parameter
        | HighlightKind::Module
        | HighlightKind::BuiltinVariable => syntax.variable,
        HighlightKind::Tag | HighlightKind::Heading => syntax.function,
        HighlightKind::Label | HighlightKind::Link | HighlightKind::Operator => syntax.operator,
        HighlightKind::Punctuation => syntax.punctuation,
        HighlightKind::DiffAdded => theme().status.added,
        HighlightKind::DiffRemoved | HighlightKind::LogError => theme().status.removed,
        HighlightKind::LogWarning => theme().status.modified,
        HighlightKind::LogSuccess => theme().status.added,
    }
}
