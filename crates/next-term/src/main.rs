//! next-term: tiled terminals, AI agent sessions and a modal code editor in
//! one fast, GPU-drawn window.
//!
//! Usage: `next-term [PROJECT_FOLDER]` (default: the current folder).
//!
//! This is the application entry point. It:
//! 1. loads the user's settings and works out the project folder,
//! 2. starts the GPUI application (event loop + GPU renderer),
//! 3. registers keyboard shortcuts, and
//! 4. opens the main window with a [`Workspace`] inside.
//!
//! Module overview:
//! - [`actions`]: named commands (split, copy, ...) and their shortcuts.
//! - [`chrome`]: colours (from the active theme) and sizes of bars and dividers.
//! - [`font`]: font settings and cell sizes shared by terminals and editors.
//! - [`workspace`]: the root view of a window; owns and lays out the panes.
//! - [`terminal_view`]: a pane showing one terminal session.
//! - [`terminal_paint`]: draws a terminal screen snapshot with the GPU.
//! - [`file_tree_view`]: the project file tree sidebar.
//! - [`editor_view`]: a pane editing a file (Vim keys, highlighting, git diff).
//! - [`editor_line`]: lays out one editor line (tabs, colours, cursor).
//! - [`syntax_theme`]: colours for syntax highlighting and diffs.
//! - [`leader`]: Spacemacs-style `Space` key sequences and their commands.
//! - [`picker`]: the find-file / search / theme popup.
//! - [`context_menu`]: the right-click menu.
//! - [`icons`]: the bar's icons.
//! - [`dropped`]: files dragged onto a terminal, as paths for the shell.
//! - [`file_colors`]: file tree colours by file type.
//! - [`theme`]: the active theme as terminal colours.

mod actions;
mod analyze;
mod changes;
mod chrome;
mod context_menu;
mod dropped;
mod editor_line;
mod editor_view;
mod file_colors;
mod file_tree_view;
mod font;
mod history;
mod icons;
mod leader;
mod netroute;
mod notebook;
mod notes_view;
mod zim_markup;
mod picker;
mod primary;
mod route_view;
mod scrollbar;
mod syntax_theme;
mod sysmon;
mod system_monitor;
mod terminal_logs;
mod terminal_paint;
mod terminal_view;
mod line_input;
mod invest_view;
mod todo_view;
mod toast;
mod text_area;
mod theme;
mod workspace;

use std::path::PathBuf;

use gpui::{App, AppContext as _, Bounds, TaskExt as _, WindowBounds, WindowOptions, px, size};

/// The desktop's name for the app (see packaging/linux/next-term.desktop).
const APP_ID: &str = "next-term";
use gpui_platform::application;
use nt_config::Config;

use crate::workspace::Workspace;

fn main() {
    // Log level comes from RUST_LOG, e.g. `RUST_LOG=debug next-term`.
    env_logger::init();

    let config = Config::load_or_default();
    let project_root = match project_root_from_args() {
        Ok(root) => root,
        Err(error) => {
            eprintln!("next-term: {error:#}");
            std::process::exit(2);
        }
    };

    application().run(move |cx: &mut App| {
        actions::register(cx);

        let bounds = Bounds::centered(None, size(px(1200.0), px(750.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            // The window's class (X11 WM_CLASS, Wayland app id): it ties
            // the window to next-term.desktop, so the Dash / taskbar shows
            // its icon instead of a generic one.
            app_id: Some(APP_ID.to_string()),
            ..WindowOptions::default()
        };
        // Opening a window finishes asynchronously; if it fails, the error
        // is logged.
        cx.open_window(options, move |window, cx| {
            cx.new(|cx| Workspace::new(&config, project_root, window, cx))
        })
        .detach_and_log_err(cx);

        // Closing the last window quits (the session was saved just before).
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        // Bring the app to the front when it starts.
        cx.activate(true);
    });
}

/// The project folder: the first command-line argument if given, otherwise
/// the current folder. Returned as an absolute path.
fn project_root_from_args() -> anyhow::Result<PathBuf> {
    let path = match std::env::args_os().nth(1) {
        Some(argument) => PathBuf::from(argument),
        None => std::env::current_dir()?,
    };
    let path = path
        .canonicalize()
        .map_err(|error| anyhow::anyhow!("{}: {error}", path.display()))?;
    anyhow::ensure!(path.is_dir(), "{} is not a folder", path.display());
    Ok(path)
}
