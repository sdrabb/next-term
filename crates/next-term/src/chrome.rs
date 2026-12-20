//! Colours and sizes of the window "chrome": everything around the panes'
//! content, such as the tab bar, pane title bars and split dividers.
//!
//! Colours come from the active theme (`nt_theme::current()`), so switching
//! themes changes them all; views just redraw.

use gpui::{Pixels, Rgba, px, rgb};

/// The active theme's colours.
fn theme() -> &'static nt_theme::Theme {
    nt_theme::current()
}

/// Window background, behind everything.
pub fn window_background() -> Rgba {
    rgb(theme().ui.background)
}

/// Background of the tab bar, pane title bars, sidebar and popups.
pub fn bar_background() -> Rgba {
    rgb(theme().ui.surface)
}

/// Text on bars.
pub fn bar_text() -> Rgba {
    rgb(theme().ui.subtext)
}

/// Highlight for the focused pane's title bar and the active tab.
pub fn accent() -> Rgba {
    rgb(theme().ui.accent)
}

/// Title bar colour while broadcasting, so it's obvious that typing goes
/// to every terminal.
pub fn broadcast() -> Rgba {
    rgb(theme().status.removed)
}

/// Text drawn on top of an accent-coloured background.
pub fn text_on_accent() -> Rgba {
    rgb(theme().ui.background)
}

/// Error messages.
pub fn error_text() -> Rgba {
    rgb(theme().status.removed)
}

/// Lines between split panes, and selected rows.
pub fn divider() -> Rgba {
    rgb(theme().ui.overlay)
}

/// Background of the shown view's name in the view bar (Terminals / Code).
pub fn view_active() -> Rgba {
    rgb(theme().ui.accent_alt)
}

/// Faint text for hints, e.g. "Ctrl+Shift+Space → Code".
pub fn hint_text() -> Rgba {
    rgb(theme().ui.muted)
}

/// Thickness of the line between split panes.
pub const DIVIDER_THICKNESS: Pixels = px(1.0);

/// Height of each pane's title bar.
pub const TITLE_BAR_HEIGHT: Pixels = px(20.0);

/// Height of the tab bar.
pub const TAB_BAR_HEIGHT: Pixels = px(32.0);
