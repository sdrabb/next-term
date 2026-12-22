//! Colours, sizes and shared pieces (buttons, key hints) of the window
//! "chrome": everything around the panes' content.
//!
//! The look follows a few Gestalt principles, so that structure is seen
//! rather than read:
//! - *figure and ground*: panes are surfaces on a [`ground`]; the focused
//!   one is lighter, with a ring;
//! - *proximity*: things that belong to one task are together, and space
//!   (not lines) keeps groups apart;
//! - *similarity*: a colour means one thing everywhere: [`accent`] focus
//!   and the main action, [`attention`] "waits for you", [`broadcast`]
//!   typing in several terminals (and errors).
//!
//! Colours come from the active theme (`nt_theme::current()`), so switching
//! themes changes them all; views just redraw.

use gpui::{
    Div, ElementId, InteractiveElement as _, ParentElement as _, Pixels, Rgba, SharedString, Stateful,
    Styled as _, div, px, rgb,
};

/// The active theme's colours.
fn theme() -> &'static nt_theme::Theme {
    nt_theme::current()
}

/// What's between and behind the panes (see `Theme::ground`).
pub fn ground() -> Rgba {
    rgb(theme().ground())
}

/// A pane's background: a little lighter while it has the focus.
pub fn pane_background(focused: bool) -> Rgba {
    rgb(if focused { theme().focused_background() } else { theme().ui.background })
}

/// "This needs you": a terminal waiting for an answer. Used for nothing
/// else, so it's recognised wherever it shows.
pub fn attention() -> Rgba {
    rgb(theme().attention())
}

/// Main text, for what has the focus.
pub fn text() -> Rgba {
    rgb(theme().ui.text)
}

/// Background of views and pages.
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

/// Quiet text for hints, readable on every surface.
pub fn hint_text() -> Rgba {
    rgb(theme().readable_muted())
}

/// Height of each pane's title bar, and of the views' toolbars.
pub const TITLE_BAR_HEIGHT: Pixels = px(28.0);

/// Height of an editor's status line.
pub const EDITOR_STATUS_HEIGHT: Pixels = px(24.0);

/// Height of the tab bar.
pub const TAB_BAR_HEIGHT: Pixels = px(40.0);

/// Height of the status bar at the bottom of the window.
pub const STATUS_BAR_HEIGHT: Pixels = px(28.0);

/// How round the panes' corners are.
pub const PANE_RADIUS: Pixels = px(8.0);

/// Width of the bar of views at the left, with and without their names.
pub fn view_bar_width(names: bool) -> Pixels {
    px(if names { 76.0 } else { 48.0 })
}

// ----- Pieces every view shares --------------------------------------------------------

/// A surface (a pane, a list, a card): one region, told apart from its
/// neighbours by its background and the ground around it, not by lines.
pub fn surface() -> Div {
    div().rounded(PANE_RADIUS).overflow_hidden().bg(window_background())
}

/// A button. Give a view one [`primary_button`] at most: that's where the
/// eye goes first.
pub fn button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    plain_button(id, label).cursor_pointer().hover(|style| style.opacity(0.85))
}

/// What all buttons share. The hover style is each one's own: GPUI panics
/// when it's set twice.
fn plain_button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id.into())
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .px_2()
        .rounded_md()
        .bg(divider())
        .text_color(text())
        .child(label.into())
}

/// The view's main action.
pub fn primary_button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    button(id, label).bg(accent()).text_color(text_on_accent())
}

/// A command with less weight: text only, until hovered.
pub fn quiet_button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    plain_button(id, label)
        .bg(gpui::transparent_black())
        .text_color(bar_text())
        .cursor_pointer()
        .hover(|style| style.bg(divider()))
}

/// A button that can't be used now.
pub fn disabled_button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    plain_button(id, label).text_color(hint_text()).cursor_default()
}

/// The keys of a command, e.g. `Ctrl+Shift+E`.
pub fn key(keys: impl Into<SharedString>) -> Div {
    div().flex_shrink_0().px_1p5().rounded_sm().bg(divider()).text_color(text()).text_xs().child(keys.into())
}

/// What a key does, then the key: "Stage `s`".
pub fn key_hint(what: impl Into<SharedString>, keys: impl Into<SharedString>) -> Div {
    div().flex().flex_shrink_0().items_center().gap_1p5().child(what.into()).child(key(keys))
}

/// The dot marking something that waits for you.
pub fn attention_dot() -> Div {
    div().flex_shrink_0().size(px(7.0)).rounded_full().bg(attention())
}
