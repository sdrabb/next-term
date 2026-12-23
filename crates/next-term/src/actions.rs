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
//! - `"Terminal"`: only while a terminal pane is focused;
//! - `"FileTree"`: while the sidebar is focused. Plain letters (j, k, ...)
//!   are safe there, unlike in a terminal;
//! - `"Editor"`: while an editor is focused. Its Vim keys are handled by
//!   the editor itself; only app-style shortcuts (save, copy, ...) are here;
//! - `"Editor && vscode"`: an editor in VS Code mode, with VS Code's
//!   shortcuts (Cmd on macOS, Ctrl on Linux). There, some window-wide keys
//!   (Alt+arrows, Ctrl+Shift+arrows) are switched off with `NoAction`, so
//!   the editor gets them as in VS Code (move lines, select by word).
//! - `"Workspace && vscode && code_view"`: VS Code's window-level
//!   shortcuts (Ctrl+P, Ctrl+Shift+P, Ctrl+Shift+F, Ctrl+B, Ctrl+O,
//!   Ctrl+Shift+G) anywhere in the Code view in VS Code mode, even with no
//!   file open or the file tree focused.
//!
//! The shortcuts follow Terminator's defaults on both macOS and Linux, so
//! muscle memory carries over. Ctrl+Shift+<letter> combinations are safe
//! because shells don't use them. macOS also gets the usual Cmd+C, Cmd+V
//! and Cmd+Q.

use gpui::{App, KeyBinding, NoAction, actions};

// App-wide commands.
actions!(app, [Quit, ToggleFullScreen]);

/// Use the network on this device for the internet (`None`: let the system
/// decide). Only run from the route menu.
#[derive(Debug, Clone, PartialEq, gpui::Action)]
#[action(namespace = workspace, no_json)]
pub struct UseInternetRoute(pub Option<String>);

/// Turn the network card `device` on or off. `sure`: without asking, even
/// if the internet goes through it. Only run from the route menu.
#[derive(Debug, Clone, PartialEq, gpui::Action)]
#[action(namespace = workspace, no_json)]
pub struct TurnNetworkCard {
    pub device: String,
    pub on: bool,
    pub sure: bool,
}

/// The change that wrote a line of the editor (from 0; `None`: the cursor's),
/// in the History view (SPC g w).
#[derive(Debug, Clone, PartialEq, gpui::Action)]
#[action(namespace = editor, no_json)]
pub struct ShowLineChange(pub Option<usize>);

// Layout commands, handled by the workspace.
actions!(
    workspace,
    [
        SplitHorizontally, // one pane above the other (Terminator's name)
        SplitVertically,   // panes side by side (Terminator's name)
        ClosePane,
        NewTab,
        NextTab,
        // Closing tabs (the tab's right-click menu, SPC l x / o / r / a).
        CloseTab,
        CloseOtherTabs,
        CloseTabsToTheRight,
        CloseAllTabs,
        CopyTabFileName, // the tab's file name (its right-click menu)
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
        ToggleAgentPanel,  // the AI agent beside the code (SPC a s)
        FocusAgent,        // from the code to the agent, and back
        NextWaiting,       // the next terminal waiting for you (SPC a n)
        BroadcastAll,
        BroadcastOff,
        ToggleFileTree,
        SwitchView,        // Ctrl+Shift+Space: Terminals <-> Code
        FindFile,          // fuzzy file finder (SPC p f)
        SearchProject,     // search text in the project (SPC /)
        SwitchBuffer,      // list of open files (SPC b b)
        AlternateFile,     // back to the previous file (SPC TAB)
        SearchBuffer,      // search lines of the current file (SPC s s)
        ShowTerminals,     // go to the Terminals view
        ShowCode,          // go to the Code view
        ShowInCode,        // open the focused terminal's folder in the Code view
        SelectTheme,       // theme picker (SPC T s)
        NextTheme,         // next theme (SPC T n)
        CommandPalette,    // every leader command, searchable (SPC SPC)
        SwitchProject,     // a recently used project (SPC p p)
        FindFolder,        // a folder of the project, in the tree (SPC p d)
        RecentFiles,       // files of the project opened recently (SPC p r)
        RecentFilesEverywhere, // files of any project opened recently (SPC f r)
        ProjectBuffers,    // the project's open files (SPC p b)
        ProjectTree,       // the file tree at the project root (SPC p t)
        ProjectTerminal,   // a terminal tab at the project root (SPC p ')
        CloseProjectFiles, // close the project's saved files (SPC p k)
        RefreshProject,    // re-read the project's folders (SPC p I)
        BalanceSplits,     // equal sizes for all splits (SPC w =)
        OpenSettings,      // the settings file (SPC f e d)
        FocusPane1,        // SPC 1 ... SPC 9: the n-th pane of the tab
        FocusPane2,
        FocusPane3,
        FocusPane4,
        FocusPane5,
        FocusPane6,
        FocusPane7,
        FocusPane8,
        FocusPane9,
        ToggleKeymap, // Vim <-> VS Code editing (SPC t v)
        RevealInTree, // show the focused file in the file tree
        ShowChanges,  // the Changes view: review, stage, commit (F9, SPC g s)
        ShowChangedFiles, // the sidebar's list of changed files (Ctrl+Shift+G, SPC g c)
        ShowHistory,  // the History view: commits, like gitk (F10, SPC g l)
        FileHistory,  // the History view of the focused file (SPC g f)
        ChooseInternetRoute, // the menu of networks to reach the internet by (SPC t r)
        ShowInvestments, // the Investments view, if on (Alt+5, SPC t i)
        ToggleInvestmentsTab, // turns the Investments tab on / off (SPC t I)
        OpenMenu,     // the "Open" menu of the bar (Ctrl+Alt+O)
        OpenFile,     // open any file with the system's file chooser (SPC f o)
        OpenFolder,   // open any folder as the project (SPC p o)
    ]
);

// Commands in the file tree sidebar.
actions!(
    file_tree,
    [
        SelectNext,
        SelectPrevious,
        Activate,
        Expand,
        Collapse,
        Dismiss
    ]
);

// Commands in the editor. (Most editing is Vim keys, handled by the
// editor itself; these are the shortcuts that also work outside Vim.)
actions!(
    editor,
    [
        Save,
        ToggleDiff,
        ToggleBlame,   // who wrote each line, beside it (SPC g b)
        ToggleAnalyze, // Analyze mode: read the file through grep (SPC t a)
        ToggleWhitespace,
        ToggleLineNumbers,
        CopyFilePath,
        // The file's path from the project folder (SPC f Y, Ctrl+Alt+Shift+C).
        CopyRelativeFilePath,
        // The selected lines on the repository's website (GitHub, GitLab,
        // Azure DevOps...): open them in the browser, or copy the link.
        OpenOnRemote,
        CopyRemoteLink,
        // The selected lines, into the prompt of the AI agent running in a
        // terminal (handled by the workspace).
        SendToAgent,
        // Notes (a Zim notebook, see workspace/notes.rs): add the selection
        // to a page, show the notebook, export the open page.
        AddToNotes,
        // The date and time ("2026-12-18 15:50") at the cursor, as Zim's
        // Ctrl+D (handled by the editor).
        InsertDateTime,
        ShowNotes,
        // A new note, in Notes; a note written in a small box over what
        // you're doing.
        NewNote,
        QuickNote,
        // The notes' list: recent ones, or the folders.
        ToggleNotesFolders,
        ExportNotes,
        // VS Code-style editing commands (also in the right-click menu).
        Cut,
        Undo,
        Redo,
        SelectAll,
        ToggleComment,
        FindInFile,
        FindNext,
        FindPrevious,
        GoToLine,
        DeleteLine,
        SelectLine,
        // In a notes page.
        TickBox,
        MoveLineUp,
        MoveLineDown,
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
        ClearScrollback,
        ResetTerminal,
        ToggleLongLines,
    ]
);

/// How the first shortcut of `action` is written ("Ctrl+Shift+E"), if it
/// has one.
pub fn shortcut(action: &dyn gpui::Action, cx: &App) -> Option<String> {
    let keymap = cx.key_bindings();
    let keymap = keymap.borrow();
    let binding = keymap.bindings_for_action(action).next()?;
    let keys: Vec<String> = binding.keystrokes().iter().map(|keystroke| key_text(keystroke.inner())).collect();
    Some(keys.join(" "))
}

/// A keystroke as people write it: "Ctrl+Shift+E", "Alt+Left".
fn key_text(keystroke: &gpui::Keystroke) -> String {
    let modifiers = keystroke.modifiers;
    let mut parts: Vec<String> = [
        (modifiers.control, "Ctrl"),
        (modifiers.alt, "Alt"),
        (modifiers.shift, "Shift"),
        (modifiers.platform, "Cmd"),
    ]
    .into_iter()
    .filter(|(held, _)| *held)
    .map(|(_, name)| name.to_string())
    .collect();
    parts.push(match keystroke.key.as_str() {
        "pageup" => "PageUp".into(),
        "pagedown" => "PageDown".into(),
        key => {
            let mut chars = key.chars();
            chars.next().map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect())
        }
    });
    parts.join("+")
}

/// `primary!("c")`: VS Code's main modifier plus a key, as a key binding:
/// "cmd-c" on macOS, "ctrl-c" on Linux (built at compile time, since key
/// bindings take `'static` strings).
#[cfg(target_os = "macos")]
macro_rules! primary {
    ($keys:literal) => {
        concat!("cmd-", $keys)
    };
}
#[cfg(not(target_os = "macos"))]
macro_rules! primary {
    ($keys:literal) => {
        concat!("ctrl-", $keys)
    };
}

/// Registers app-wide command handlers and all key bindings.
pub fn register(cx: &mut App) {
    cx.on_action(|_: &Quit, cx: &mut App| cx.quit());

    let workspace = Some("Workspace");
    let terminal = Some("Terminal");
    let file_tree = Some("FileTree");
    let editor = Some("Editor");
    let text_area = Some("TextArea");
    let history = Some("HistoryList");
    let (notes, notes_page) = (Some("Notes"), Some("NotesPage"));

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
        // Project file tree: show/hide and focus it.
        KeyBinding::new("ctrl-shift-b", ToggleFileTree, workspace),
        // Not a Terminator shortcut: switches between the Terminals view
        // (agent sessions) and the Code view (file tree and editors).
        // Many layouts have no backtick key for Ctrl+` (VS Code's "toggle
        // terminal"), so Ctrl+Shift+Space works everywhere: every keyboard
        // has a space bar, and terminals have no use for this combination.
        KeyBinding::new("ctrl-shift-space", SwitchView, workspace),
        KeyBinding::new("ctrl-`", SwitchView, workspace),
        // The Changes view (git review, stage, commit), like git-cola.
        KeyBinding::new("f9", ShowChanges, workspace),
        KeyBinding::new("ctrl-shift-g", ShowChangedFiles, workspace),
        KeyBinding::new("f12", ShowNotes, workspace),
        KeyBinding::new("f10", ShowHistory, workspace),
        // Opening a file or a folder (the "Open" menu of the bar). Plain
        // Ctrl+O belongs to the shell, so the window-wide key adds Alt.
        KeyBinding::new("ctrl-alt-o", OpenMenu, workspace),
        // The commit message box: the clipboard.
        KeyBinding::new("ctrl-shift-v", Paste, text_area),
        KeyBinding::new("ctrl-v", Paste, text_area),
        KeyBinding::new("ctrl-shift-c", Copy, text_area),
        KeyBinding::new("ctrl-c", Copy, text_area),
        // File tree navigation (Vim keys and arrows).
        KeyBinding::new("j", SelectNext, file_tree),
        KeyBinding::new("down", SelectNext, file_tree),
        KeyBinding::new("k", SelectPrevious, file_tree),
        KeyBinding::new("up", SelectPrevious, file_tree),
        KeyBinding::new("enter", Activate, file_tree),
        KeyBinding::new("l", Expand, file_tree),
        KeyBinding::new("right", Expand, file_tree),
        KeyBinding::new("h", Collapse, file_tree),
        KeyBinding::new("left", Collapse, file_tree),
        KeyBinding::new("escape", Dismiss, file_tree),
        // Editor: save, diff against git, and the clipboard.
        KeyBinding::new("ctrl-s", Save, editor),
        KeyBinding::new("ctrl-shift-d", ToggleDiff, editor),
        KeyBinding::new("ctrl-shift-a", ToggleAnalyze, editor),
        KeyBinding::new("ctrl-shift-c", Copy, editor),
        KeyBinding::new("ctrl-shift-l", SendToAgent, editor),
        KeyBinding::new("ctrl-shift-j", FocusAgent, None),
        // In a notes page, Ctrl+D inserts the date and time, as in Zim.
        KeyBinding::new("ctrl-d", InsertDateTime, notes_page),
        KeyBinding::new("alt-up", MoveLineUp, notes_page),
        KeyBinding::new("alt-down", MoveLineDown, notes_page),
        // Selecting by word, not resizing panes.
        KeyBinding::new("ctrl-shift-left", NoAction {}, notes_page),
        KeyBinding::new("ctrl-shift-right", NoAction {}, notes_page),
        KeyBinding::new(primary!("x"), Cut, notes_page),
        KeyBinding::new(primary!("z"), Undo, notes_page),
        KeyBinding::new(primary!("shift-z"), Redo, notes_page),
        KeyBinding::new("ctrl-y", Redo, notes_page),
        KeyBinding::new(primary!("a"), SelectAll, notes_page),
        // Anywhere in Notes: find a note, write one.
        KeyBinding::new(primary!("p"), FindFile, notes),
        KeyBinding::new(primary!("f"), FindFile, notes),
        KeyBinding::new(primary!("n"), NewNote, notes),
        KeyBinding::new(primary!("e"), ToggleNotesFolders, notes),
        // Anywhere at all: a quick note.
        KeyBinding::new(if cfg!(target_os = "macos") { "cmd-alt-n" } else { "ctrl-alt-n" }, QuickNote, workspace),
        // The file's path, as VS Code: Alt+Shift+C full, with Ctrl relative
        // (in the file tree: the selected file's).
        KeyBinding::new("alt-shift-c", CopyFilePath, editor),
        KeyBinding::new("ctrl-alt-shift-c", CopyRelativeFilePath, editor),
        KeyBinding::new("alt-shift-c", CopyFilePath, file_tree),
        KeyBinding::new("ctrl-alt-shift-c", CopyRelativeFilePath, file_tree),
        // The History view: copy the selected text (or the commit id).
        KeyBinding::new("ctrl-shift-c", Copy, history),
        KeyBinding::new("ctrl-c", Copy, history),
        KeyBinding::new("ctrl-shift-l", SendToAgent, history),
        KeyBinding::new("cmd-c", Copy, history),
        KeyBinding::new("ctrl-shift-v", Paste, editor),
    ]);

    bind_vscode_keys(cx);

    // Straight to a view: Alt+1 Terminals, Alt+2 Code, Alt+3 Changes (on
    // macOS, Cmd+1/2/3 below; Alt+digit types characters there).
    if !cfg!(target_os = "macos") {
        cx.bind_keys([
            KeyBinding::new("alt-1", ShowTerminals, workspace),
            KeyBinding::new("alt-2", ShowCode, workspace),
            KeyBinding::new("alt-3", ShowChanges, workspace),
            KeyBinding::new("alt-4", ShowNotes, workspace),
            KeyBinding::new("alt-5", ShowInvestments, workspace),
        ]);
    }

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
            KeyBinding::new("cmd-b", ToggleFileTree, workspace),
            KeyBinding::new("cmd-s", Save, editor),
            // Straight to a view.
            KeyBinding::new("cmd-1", ShowTerminals, workspace),
            KeyBinding::new("cmd-2", ShowCode, workspace),
            KeyBinding::new("cmd-3", ShowChanges, workspace),
            KeyBinding::new("cmd-4", ShowNotes, workspace),
            KeyBinding::new("cmd-5", ShowInvestments, workspace),
            KeyBinding::new("cmd-o", OpenMenu, workspace),
            KeyBinding::new("cmd-v", Paste, text_area),
            KeyBinding::new("cmd-c", Copy, text_area),
            // VS Code's finder and project search.
            KeyBinding::new("cmd-p", FindFile, workspace),
            KeyBinding::new("cmd-shift-f", SearchProject, workspace),
            KeyBinding::new("cmd-c", Copy, editor),
            KeyBinding::new("cmd-v", Paste, editor),
        ]);
    }
}

/// VS Code's shortcuts, for editors in VS Code mode. `primary` is Cmd on
/// macOS and Ctrl on Linux, as in VS Code itself.
fn bind_vscode_keys(cx: &mut App) {
    let vscode = Some("Editor && vscode");
    let mut bindings = vec![
        KeyBinding::new(primary!("c"), Copy, vscode),
        KeyBinding::new(primary!("x"), Cut, vscode),
        KeyBinding::new(primary!("v"), Paste, vscode),
        KeyBinding::new(primary!("z"), Undo, vscode),
        KeyBinding::new(primary!("shift-z"), Redo, vscode),
        KeyBinding::new(primary!("a"), SelectAll, vscode),
        KeyBinding::new(primary!("/"), ToggleComment, vscode),
        KeyBinding::new(primary!("f"), FindInFile, vscode),
        KeyBinding::new("f3", FindNext, vscode),
        KeyBinding::new("shift-f3", FindPrevious, vscode),
        KeyBinding::new("ctrl-g", GoToLine, vscode),
        KeyBinding::new(primary!("shift-k"), DeleteLine, vscode),
        KeyBinding::new(primary!("l"), SelectLine, vscode),
        KeyBinding::new(primary!("s"), Save, vscode),
        // VS Code's window-level shortcuts.
        KeyBinding::new(primary!("b"), ToggleFileTree, vscode),
        KeyBinding::new(primary!("p"), FindFile, vscode),
        KeyBinding::new(primary!("o"), OpenFile, vscode),
        KeyBinding::new(primary!("shift-p"), CommandPalette, vscode),
        KeyBinding::new(primary!("shift-f"), SearchProject, vscode),
        KeyBinding::new(primary!("w"), ClosePane, vscode),
        // VS Code's Source Control view.
        KeyBinding::new(primary!("shift-g"), ShowChanges, vscode),
        // These keys are the editor's in VS Code (move or copy lines,
        // select by word): switch off the window's pane focus / resize.
        // In one-line inputs (Investments) and the commit box,
        // Alt+←/→ move by word, not between panes.
        KeyBinding::new("alt-left", NoAction {}, Some("TextArea")),
        KeyBinding::new("alt-right", NoAction {}, Some("TextArea")),
        KeyBinding::new("alt-up", NoAction {}, vscode),
        KeyBinding::new("alt-down", NoAction {}, vscode),
        KeyBinding::new("alt-left", NoAction {}, vscode),
        KeyBinding::new("alt-right", NoAction {}, vscode),
        KeyBinding::new("ctrl-shift-left", NoAction {}, vscode),
        KeyBinding::new("ctrl-shift-right", NoAction {}, vscode),
        KeyBinding::new("ctrl-shift-up", NoAction {}, vscode),
        KeyBinding::new("ctrl-shift-down", NoAction {}, vscode),
    ];
    // The window-level ones also work anywhere in the Code view, not only
    // in an editor: with no file open, in the file tree, in a terminal
    // there (as in VS Code, where the terminal lets them through).
    let code_view = Some("Workspace && vscode && code_view");
    bindings.extend([
        KeyBinding::new(primary!("b"), ToggleFileTree, code_view),
        KeyBinding::new(primary!("p"), FindFile, code_view),
        KeyBinding::new(primary!("o"), OpenFile, code_view),
        KeyBinding::new(primary!("shift-p"), CommandPalette, code_view),
        KeyBinding::new(primary!("shift-f"), SearchProject, code_view),
        KeyBinding::new(primary!("shift-g"), ShowChanges, code_view),
    ]);
    if cfg!(target_os = "macos") {
        bindings.push(KeyBinding::new("cmd-g", FindNext, vscode));
        bindings.push(KeyBinding::new("cmd-shift-g", FindPrevious, vscode));
    } else {
        bindings.push(KeyBinding::new("ctrl-y", Redo, vscode));
    }
    cx.bind_keys(bindings);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_written_as_people_do() {
        fn text(keys: &'static str) -> String {
            key_text(&gpui::Keystroke::parse(keys).unwrap())
        }
        assert_eq!(text("ctrl-shift-e"), "Ctrl+Shift+E");
        assert_eq!(text("alt-left"), "Alt+Left");
        assert_eq!(text("ctrl-pagedown"), "Ctrl+PageDown");
        assert_eq!(text("f11"), "F11");
    }
}
