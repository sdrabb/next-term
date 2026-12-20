//! Named commands and their keyboard shortcuts.
//!
//! GPUI separates *what* a command does (an "action", handled by a view)
//! from *which key* triggers it (a "key binding"). Shortcuts are matched
//! before raw key events, so a shortcut such as Ctrl+Shift+O never reaches
//! the shell; every other key goes on to the focused terminal.
//!
//! Each binding has a *context* naming the part of the UI where it applies:
//! - `None`: everywhere;
//! - `"Workspace"`: anywhere in a window (handled by `Workspace`);
//! - `"Terminal"`: only while a terminal pane is focused.
//!
//! The shortcuts follow Terminator's defaults on both macOS and Linux, so
//! muscle memory carries over. Ctrl+Shift+<letter> combinations are safe
//! because shells don't use them. macOS also gets the usual Cmd+C, Cmd+V
//! and Cmd+Q.

use gpui::{App, KeyBinding, actions};

// App-wide commands.
actions!(app, [Quit, ToggleFullScreen]);

// Layout commands, handled by the workspace.
actions!(
    workspace,
    [
        SplitHorizontally, // one pane above the other (Terminator's name)
        SplitVertically,   // panes side by side (Terminator's name)
        ClosePane,
        NewTab,
        NextTab,
        PreviousTab,
        FocusLeft,
        FocusRight,
        FocusUp,
        FocusDown,
        FocusNextPane,
        FocusPreviousPane,
        ResizeLeft,
        ResizeRight,
        ResizeUp,
        ResizeDown,
        ToggleMaximize,
        BroadcastAll,
        BroadcastOff,
    ]
);

// Commands handled by the focused terminal pane.
actions!(
    terminal,
    [
        Copy,
        Paste,
        ScrollPageUp,
        ScrollPageDown,
        IncreaseFontSize,
        DecreaseFontSize,
        ResetFontSize,
    ]
);

/// Registers app-wide command handlers and all key bindings.
pub fn register(cx: &mut App) {
    cx.on_action(|_: &Quit, cx: &mut App| cx.quit());

    let workspace = Some("Workspace");
    let terminal = Some("Terminal");

    cx.bind_keys([
        // Quit and full screen.
        KeyBinding::new("ctrl-shift-q", Quit, None),
        KeyBinding::new("f11", ToggleFullScreen, workspace),
        // Splits, tabs and closing.
        KeyBinding::new("ctrl-shift-o", SplitHorizontally, workspace),
        KeyBinding::new("ctrl-shift-e", SplitVertically, workspace),
        KeyBinding::new("ctrl-shift-w", ClosePane, workspace),
        KeyBinding::new("ctrl-shift-t", NewTab, workspace),
        KeyBinding::new("ctrl-pagedown", NextTab, workspace),
        KeyBinding::new("ctrl-pageup", PreviousTab, workspace),
        // Moving between panes.
        KeyBinding::new("alt-left", FocusLeft, workspace),
        KeyBinding::new("alt-right", FocusRight, workspace),
        KeyBinding::new("alt-up", FocusUp, workspace),
        KeyBinding::new("alt-down", FocusDown, workspace),
        KeyBinding::new("ctrl-tab", FocusNextPane, workspace),
        KeyBinding::new("ctrl-shift-n", FocusNextPane, workspace),
        KeyBinding::new("ctrl-shift-tab", FocusPreviousPane, workspace),
        KeyBinding::new("ctrl-shift-p", FocusPreviousPane, workspace),
        // Resizing and maximising.
        KeyBinding::new("ctrl-shift-left", ResizeLeft, workspace),
        KeyBinding::new("ctrl-shift-right", ResizeRight, workspace),
        KeyBinding::new("ctrl-shift-up", ResizeUp, workspace),
        KeyBinding::new("ctrl-shift-down", ResizeDown, workspace),
        KeyBinding::new("ctrl-shift-x", ToggleMaximize, workspace),
        // Broadcast: type into every terminal at once.
        KeyBinding::new("alt-a", BroadcastAll, workspace),
        KeyBinding::new("alt-o", BroadcastOff, workspace),
        // Terminal: clipboard, history, font size.
        KeyBinding::new("ctrl-shift-c", Copy, terminal),
        KeyBinding::new("ctrl-shift-v", Paste, terminal),
        KeyBinding::new("shift-pageup", ScrollPageUp, terminal),
        KeyBinding::new("shift-pagedown", ScrollPageDown, terminal),
        KeyBinding::new("ctrl-=", IncreaseFontSize, terminal),
        KeyBinding::new("ctrl-+", IncreaseFontSize, terminal),
        KeyBinding::new("ctrl--", DecreaseFontSize, terminal),
        KeyBinding::new("ctrl-0", ResetFontSize, terminal),
    ]);

    // The usual macOS shortcuts, alongside Terminator's.
    if cfg!(target_os = "macos") {
        cx.bind_keys([
            KeyBinding::new("cmd-q", Quit, None),
            KeyBinding::new("cmd-c", Copy, terminal),
            KeyBinding::new("cmd-v", Paste, terminal),
            KeyBinding::new("cmd-=", IncreaseFontSize, terminal),
            KeyBinding::new("cmd--", DecreaseFontSize, terminal),
            KeyBinding::new("cmd-0", ResetFontSize, terminal),
            KeyBinding::new("ctrl-cmd-f", ToggleFullScreen, workspace),
        ]);
    }
}
