//! next-term: tiled terminals, AI agent sessions and a modal code editor in
//! one fast, GPU-drawn window.
//!
//! This is the application entry point. It:
//! 1. loads the user's settings,
//! 2. starts the GPUI application (event loop + GPU renderer),
//! 3. registers keyboard shortcuts, and
//! 4. opens the main window with a [`Workspace`] inside.
//!
//! Module overview:
//! - [`actions`]: named commands (Quit, Paste, ...) and their shortcuts.
//! - [`chrome`]: colours and sizes of tab bar, title bars and dividers.
//! - [`workspace`]: the root view of a window; owns and lays out the panes.
//! - [`terminal_view`]: a pane showing one terminal session.
//! - [`terminal_paint`]: draws a terminal screen snapshot with the GPU.

mod actions;
mod chrome;
mod terminal_paint;
mod terminal_view;
mod workspace;

use gpui::{App, AppContext as _, Bounds, TaskExt as _, WindowBounds, WindowOptions, px, size};
use gpui_platform::application;
use nt_config::Config;

use crate::workspace::Workspace;

fn main() {
    // Log level comes from RUST_LOG, e.g. `RUST_LOG=debug next-term`.
    env_logger::init();

    let config = Config::load_or_default();

    application().run(move |cx: &mut App| {
        actions::register(cx);

        let bounds = Bounds::centered(None, size(px(1000.0), px(650.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            ..WindowOptions::default()
        };
        // Opening a window finishes asynchronously; if it fails, the error
        // is logged.
        cx.open_window(options, move |window, cx| {
            cx.new(|cx| Workspace::new(&config, window, cx))
        })
        .detach_and_log_err(cx);

        // Bring the app to the front when it starts.
        cx.activate(true);
    });
}
