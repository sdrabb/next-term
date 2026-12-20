//! Colours and sizes of the window "chrome": everything around the panes'
//! content, such as the tab bar, pane title bars and split dividers.
//!
//! Kept in one place so the look can be changed (and later made
//! configurable) without hunting through view code. The palette matches the
//! terminal's default theme in `nt_terminal::Theme`.

use gpui::{Pixels, Rgba, px, rgb};

/// Window background, behind everything.
pub fn window_background() -> Rgba {
    rgb(0x1e1e2e)
}

/// Background of bars (tab bar, unfocused pane title bars).
pub fn bar_background() -> Rgba {
    rgb(0x313244)
}

/// Text on bars.
pub fn bar_text() -> Rgba {
    rgb(0xa6adc8)
}

/// Highlight for the focused pane's title bar and the active tab.
pub fn accent() -> Rgba {
    rgb(0x89b4fa)
}

/// Title bars while broadcasting, so it's obvious input goes everywhere
/// (Terminator uses red for the same reason).
pub fn broadcast() -> Rgba {
    rgb(0xf38ba8)
}

/// Text drawn on top of `accent()` or `broadcast()`.
pub fn text_on_accent() -> Rgba {
    rgb(0x1e1e2e)
}

/// Error messages.
pub fn error_text() -> Rgba {
    rgb(0xf38ba8)
}

/// Lines between split panes.
pub fn divider() -> Rgba {
    rgb(0x45475a)
}

/// Thickness of the lines between split panes.
pub const DIVIDER_THICKNESS: Pixels = px(1.0);

/// Height of each pane's title bar.
pub const TITLE_BAR_HEIGHT: Pixels = px(20.0);

/// Height of the tab bar (shown only with more than one tab).
pub const TAB_BAR_HEIGHT: Pixels = px(26.0);

/// Background of the shown view's name in the view bar (Terminals / Code).
pub fn view_active() -> Rgba {
    rgb(0xcba6f7)
}

/// Faint text for hints, e.g. "F8 → Code".
pub fn hint_text() -> Rgba {
    rgb(0x7f849c)
}
