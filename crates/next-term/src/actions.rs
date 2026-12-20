//! Named commands and their keyboard shortcuts.
//!
//! GPUI separates *what* a command does (an "action", handled by a view)
//! from *which key* triggers it (a "key binding"). Shortcuts are matched
//! before raw key events, so a shortcut such as Cmd+V never reaches the
//! shell; every other key goes on to the focused terminal.
//!
//! Each binding has a *context* naming the part of the UI where it applies.
//! `None` means everywhere; `"Terminal"` means only while a terminal pane is
//! focused (see `key_context("Terminal")` in `terminal_view.rs`).
//!
//! On Linux, Ctrl+<letter> must reach the shell (Ctrl+C, Ctrl+V, ...), so
//! app shortcuts use Ctrl+Shift instead, as in most Linux terminals.

use gpui::{App, KeyBinding, actions};

// Commands that apply to the whole app.
actions!(app, [Quit]);

// Commands handled by a terminal pane.
actions!(terminal, [Paste, ScrollPageUp, ScrollPageDown]);

/// Registers app-wide command handlers and all key bindings.
pub fn register(cx: &mut App) {
    cx.on_action(|_: &Quit, cx: &mut App| cx.quit());

    if cfg!(target_os = "macos") {
        cx.bind_keys([
            KeyBinding::new("cmd-q", Quit, None),
            KeyBinding::new("cmd-v", Paste, Some("Terminal")),
            KeyBinding::new("shift-pageup", ScrollPageUp, Some("Terminal")),
            KeyBinding::new("shift-pagedown", ScrollPageDown, Some("Terminal")),
        ]);
    } else {
        cx.bind_keys([
            KeyBinding::new("ctrl-shift-q", Quit, None),
            KeyBinding::new("ctrl-shift-v", Paste, Some("Terminal")),
            KeyBinding::new("shift-pageup", ScrollPageUp, Some("Terminal")),
            KeyBinding::new("shift-pagedown", ScrollPageDown, Some("Terminal")),
        ]);
    }
}
