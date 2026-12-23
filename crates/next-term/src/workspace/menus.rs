//! The right-click menus of panes (terminals and editors), and the bar's
//! "Open" menu.
//!
//! Every entry runs the same action as its keyboard shortcut (shown next
//! to it), on the pane that was right-clicked: the pane is focused first,
//! then the action is dispatched, exactly as if the shortcut was pressed.

use gpui::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, Entity, Focusable as _, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement as _, Pixels, Point, Styled as _, Window, anchored,
    div, point, px,
};
use nt_editor::Keymap;
use nt_workspace::{PaneId, ViewKind};

use super::{PaneView, Workspace};
use crate::actions::{
    FileHistory, ShowInvestments, ToggleInvestmentsTab, CloseTab, CloseOtherTabs, CloseTabsToTheRight, CloseAllTabs, CopyTabFileName,
    BroadcastAll, BroadcastOff, ClearScrollback, ClosePane, Copy, CopyFilePath, CopyRelativeFilePath, CopyRemoteLink,
    Cut, OpenOnRemote, SendToAgent, AddToNotes,
    DecreaseFontSize, DeleteLine, FindFile, FindInFile, GoToLine, IncreaseFontSize, NewTab,
    OpenFile, OpenFolder, OpenMenu, Paste, RecentFiles, RecentFilesEverywhere, Redo, ResetFontSize, ResetTerminal, ToggleLongLines,
    RevealInTree, SelectAll, SelectTheme, ShowInCode, SplitHorizontally, SplitVertically,
    SwitchProject, ShowLineChange, ToggleAnalyze, ToggleBlame, ToggleComment, ToggleDiff, ToggleKeymap, ToggleMaximize, Undo,
};
use crate::chrome;
use crate::context_menu::{ContextMenu, ContextMenuEvent, MenuEntry};

/// "Ctrl" or "Cmd": VS Code's main modifier on this system, for labels.
fn primary() -> &'static str {
    if cfg!(target_os = "macos") {
        "Cmd"
    } else {
        "Ctrl"
    }
}

impl Workspace {
    /// The entries of a terminal's menu.
    /// `long_lines`: whether it keeps long lines whole.
    fn terminal_menu_entries(&self, long_lines: bool) -> Vec<MenuEntry> {
        let zoomed = self
            .views
            .active_tabs()
            .is_some_and(|tabs| tabs.active().zoomed);
        let broadcast = if self.broadcasting {
            MenuEntry::item("Stop broadcasting", "Alt+O", BroadcastOff)
        } else {
            MenuEntry::item("Broadcast to all terminals", "Alt+A", BroadcastAll)
        };
        vec![
            MenuEntry::item("Copy", "Ctrl+Shift+C", Copy),
            MenuEntry::item("Paste", "Ctrl+Shift+V", Paste),
            MenuEntry::item("Add to notes", "", AddToNotes),
            MenuEntry::Separator,
            MenuEntry::item("Split right", "Ctrl+Shift+E", SplitVertically),
            MenuEntry::item("Split below", "Ctrl+Shift+O", SplitHorizontally),
            MenuEntry::item("New tab", "Ctrl+Shift+T", NewTab),
            MenuEntry::item(
                if zoomed {
                    "Restore pane"
                } else {
                    "Maximise pane"
                },
                "Ctrl+Shift+X",
                ToggleMaximize,
            ),
            MenuEntry::item("Close", "Ctrl+Shift+W", ClosePane),
            MenuEntry::Separator,
            broadcast,
            MenuEntry::item(
                if long_lines { "Wrap long lines" } else { "Don't wrap long lines" },
                "",
                ToggleLongLines,
            ),
            MenuEntry::item("Clear scrollback", "", ClearScrollback),
            MenuEntry::item("Reset terminal", "", ResetTerminal),
            MenuEntry::Separator,
            MenuEntry::item("Zoom in", "Ctrl+=", IncreaseFontSize),
            MenuEntry::item("Zoom out", "Ctrl+-", DecreaseFontSize),
            MenuEntry::item("Reset zoom", "Ctrl+0", ResetFontSize),
            MenuEntry::Separator,
            MenuEntry::item("Open this folder in Code", "", ShowInCode),
            MenuEntry::item("Theme…", "SPC T s", SelectTheme),
        ]
    }

    /// The entries of an editor's menu, with the shortcuts of the current
    /// keymap. `line`: the line that was clicked; `blame`: whether the blame
    /// column is shown.
    fn editor_menu_entries(&self, line: Option<usize>, blame: bool) -> Vec<MenuEntry> {
        // (VS Code shortcut, Vim key) for each command.
        let vscode = self.keymap == Keymap::VsCode;
        let key = |vscode_keys: &str, vim_keys: &str| {
            if vscode {
                vscode_keys.replace("Mod", primary())
            } else {
                vim_keys.to_string()
            }
        };
        let switch_label = if vscode {
            "Switch to Vim keys"
        } else {
            "Switch to VS Code keys"
        };
        let mut entries = vec![
            MenuEntry::item("Cut", key("Mod+X", "d (Visual)"), Cut),
            MenuEntry::item("Copy", key("Mod+C", "y (Visual)"), Copy),
            MenuEntry::item("Paste", key("Mod+V", "Ctrl+Shift+V"), Paste),
            MenuEntry::item("Select all", key("Mod+A", ""), SelectAll),
            MenuEntry::item("Ask the AI agent…", "Ctrl+Shift+L", SendToAgent),
            MenuEntry::item("Add to notes", "SPC n a", AddToNotes),
            MenuEntry::Separator,
            MenuEntry::item("Undo", key("Mod+Z", "u"), Undo),
            MenuEntry::item("Redo", key("Mod+Shift+Z", "Ctrl+R"), Redo),
            MenuEntry::Separator,
            MenuEntry::item("Toggle comment", key("Mod+/", ""), ToggleComment),
            MenuEntry::item("Delete line", key("Mod+Shift+K", "dd"), DeleteLine),
            MenuEntry::item("Find…", key("Mod+F", "/"), FindInFile),
            MenuEntry::item("Go to line…", key("Ctrl+G", ":"), GoToLine),
            MenuEntry::Separator,
            MenuEntry::item("Diff against last commit", "SPC g d", ToggleDiff),
            MenuEntry::item(if blame { "Hide blame" } else { "Blame (who wrote each line)" }, "SPC g b", ToggleBlame),
            MenuEntry::item("File history", "SPC g f", FileHistory),
            MenuEntry::item("Analyze (grep the file)", "SPC t a", ToggleAnalyze),
            MenuEntry::item("Show in file tree", "", RevealInTree),
            MenuEntry::item("Copy file path", "Alt+Shift+C", CopyFilePath),
            MenuEntry::item("Copy relative path", "Ctrl+Alt+Shift+C", CopyRelativeFilePath),
            MenuEntry::item("Open on the website (GitHub…)", "SPC g o", OpenOnRemote),
            MenuEntry::item("Copy web link to the lines", "SPC g y", CopyRemoteLink),
            MenuEntry::Separator,
            MenuEntry::item(switch_label, "SPC t v", ToggleKeymap),
            MenuEntry::item("Close file", key("Mod+W", "SPC b d"), ClosePane),
        ];
        if let Some(line) = line {
            let entry = MenuEntry::item(format!("The change that wrote line {}", line + 1), "SPC g w", ShowLineChange(Some(line)));
            let is_file_history = |entry: &MenuEntry| matches!(entry, MenuEntry::Item { label, .. } if label == "File history");
            let at = entries.iter().position(is_file_history).unwrap_or(entries.len());
            entries.insert(at, entry);
        }
        entries
    }

    /// Shows the menu for terminal pane `pane` at `position`.
    pub(super) fn show_terminal_menu(
        &mut self,
        pane: PaneId,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let long_lines = match self.panes.get(&pane).map(|pane| &pane.view) {
            Some(super::PaneView::Terminal(view)) => view.read(cx).keeps_long_lines(),
            _ => false,
        };
        let entries = self.terminal_menu_entries(long_lines);
        self.show_menu(Some(pane), entries, position, window, cx);
    }

    /// Shows the menu for editor pane `pane` at `position`.
    pub(super) fn show_editor_menu(
        &mut self,
        pane: PaneId,
        position: Point<Pixels>,
        line: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let blame = self.editor(pane).is_some_and(|editor| editor.read(cx).shows_blame());
        let entries = self.editor_menu_entries(line, blame);
        self.show_menu(Some(pane), entries, position, window, cx);
    }

    /// The entries of the bar's "Open" menu.
    pub(super) fn open_menu_entries(&self) -> Vec<MenuEntry> {
        vec![
            MenuEntry::item("Open folder…", "SPC p o", OpenFolder),
            MenuEntry::item("Open file…", "SPC f o", OpenFile),
            MenuEntry::Separator,
            MenuEntry::item("Recent project…", "SPC p p", SwitchProject),
            MenuEntry::item("Find file in project…", "SPC p f", FindFile),
            MenuEntry::item("Recent file in project…", "SPC p r", RecentFiles),
            MenuEntry::item("Recent file, any project…", "SPC f r", RecentFilesEverywhere),
            MenuEntry::Separator,
            MenuEntry::item(
                if self.invest.is_some() { "Hide the Investments tab" } else { "Show the Investments tab" },
                "SPC t I",
                ToggleInvestmentsTab,
            ),
        ]
    }

    /// Right-click on tab `index` in the bar.
    pub(super) fn tab_menu(&mut self, index: usize, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.views.active_tabs().map_or(0, |tabs| tabs.len());
        let mut entries = vec![MenuEntry::item("Close", "SPC l x", CloseTab)];
        if count > 1 {
            entries.push(MenuEntry::item("Close others", "SPC l o", CloseOtherTabs));
        }
        if index + 1 < count {
            entries.push(MenuEntry::item("Close to the right", "SPC l r", CloseTabsToTheRight));
        }
        entries.push(MenuEntry::item("Close all", "SPC l a", CloseAllTabs));
        if self.tab_file_name(index, cx).is_some() {
            entries.push(MenuEntry::Separator);
            entries.push(MenuEntry::item("Copy file name", "", CopyTabFileName));
        }
        self.show_menu(None, entries, position, window, cx);
        self.tab_menu_target = Some(index);
    }

    /// The name of the file tab `index` shows, if it shows one.
    fn tab_file_name(&self, index: usize, cx: &App) -> Option<String> {
        let id = self.views.active_tabs()?.iter().nth(index)?.focused();
        match &self.panes.get(&id)?.view {
            PaneView::Editor(view) => Some(view.read(cx).path().file_name()?.to_string_lossy().into_owned()),
            _ => None,
        }
    }

    pub(super) fn copy_tab_file_name(&mut self, _: &CopyTabFileName, _: &mut Window, cx: &mut Context<Self>) {
        if let Some((index, _)) = self.menu_target()
            && let Some(name) = self.tab_file_name(index, cx)
        {
            cx.write_to_clipboard(ClipboardItem::new_string(name.clone()));
            self.show_toast(crate::toast::Toast::done(format!("Copied {name}")), cx);
        }
    }

    /// The tab the Close… and Copy file name commands act on: the
    /// right-clicked one, else the shown one.
    fn menu_target(&mut self) -> Option<(usize, usize)> {
        let tabs = self.views.active_tabs()?;
        let index = self.tab_menu_target.take().unwrap_or_else(|| tabs.active_index());
        (index < tabs.len()).then_some((index, tabs.len()))
    }

    pub(super) fn close_tab_action(&mut self, _: &CloseTab, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((index, _)) = self.menu_target() {
            self.close_tab(index, window, cx);
        }
    }

    pub(super) fn close_other_tabs(&mut self, _: &CloseOtherTabs, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((index, count)) = self.menu_target() {
            self.close_tabs((0..count).filter(|&other| other != index).collect(), window, cx);
        }
    }

    pub(super) fn close_tabs_to_the_right(&mut self, _: &CloseTabsToTheRight, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((index, count)) = self.menu_target() {
            self.close_tabs((index + 1..count).collect(), window, cx);
        }
    }

    pub(super) fn close_all_tabs(&mut self, _: &CloseAllTabs, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, count)) = self.menu_target() {
            self.close_tabs((0..count).collect(), window, cx);
        }
    }

    /// Closes the shown view's tabs at `indices`. A tab with a file that
    /// has unsaved changes stays open (a toast says how many). Closing
    /// every tab doesn't quit: the Code view shows its file tree, and an
    /// empty Terminals view gives way to it.
    fn close_tabs(&mut self, indices: Vec<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tabs) = self.views.active_tabs() else { return };
        let tab_panes: Vec<Vec<PaneId>> = tabs
            .iter()
            .enumerate()
            .filter(|(index, _)| indices.contains(index))
            .map(|(_, tab)| tab.tree.panes())
            .collect();
        let mut closed = 0;
        let mut kept = 0;
        for panes in tab_panes {
            let unsaved = panes.iter().any(|id| {
                matches!(self.panes.get(id).map(|pane| &pane.view), Some(PaneView::Editor(view)) if view.read(cx).is_modified())
            });
            if unsaved {
                kept += 1;
                continue;
            }
            for id in panes {
                self.views.remove_pane(id);
                self.panes.remove(&id);
            }
            closed += 1;
        }
        if self.views.active_tabs().is_none() && self.views.active_kind() == ViewKind::Terminals {
            self.views.show(ViewKind::Code);
        }
        let noun = |n: usize| if n == 1 { "tab" } else { "tabs" };
        let toast = match (closed, kept) {
            (_, 0) => crate::toast::Toast::done(format!("Closed {closed} {}", noun(closed))),
            (_, kept) => crate::toast::Toast::failed(format!(
                "Closed {closed} {}; kept {kept} with unsaved changes (save, or close it on its own twice)",
                noun(closed)
            )),
        };
        self.show_toast(toast, cx);
        self.focus_active_pane(window, cx);
        cx.notify();
    }

    /// Right-click on the bar's Invest pill.
    pub(super) fn invest_pill_menu(&mut self, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let entries = vec![
            MenuEntry::item("Open Investments", "Alt+5", ShowInvestments),
            MenuEntry::item("Hide the Investments tab", "SPC t I", ToggleInvestmentsTab),
        ];
        self.show_menu(None, entries, position, window, cx);
    }

    /// Ctrl+Alt+O (or the "Open" button): the "Open" menu, beside the
    /// button at the bottom of the bar.
    pub(super) fn open_menu(&mut self, _: &OpenMenu, window: &mut Window, cx: &mut Context<Self>) {
        let entries = self.open_menu_entries();
        let position = point(chrome::view_bar_width(self.config.appearance.view_names), window.viewport_size().height - px(60.0));
        self.show_menu(None, entries, position, window, cx);
    }

    /// Shows a menu of `entries` at `position`. A chosen entry's action runs
    /// on `pane` (or, without one, on the shown view's focused pane).
    pub(super) fn show_menu(
        &mut self,
        pane: Option<PaneId>,
        entries: Vec<MenuEntry>,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let menu = cx.new(|cx| ContextMenu::new(entries, cx));
        let subscription = cx.subscribe_in(&menu, window, move |this, _, event, window, cx| {
            // A chosen command still needs the tab that was right-clicked.
            let tab = this.tab_menu_target;
            this.take_menu();
            if matches!(event, ContextMenuEvent::Chosen(_)) {
                this.tab_menu_target = tab;
            }
            // Back to the pane first, so the action reaches it (and the
            // workspace above it), as if its shortcut had been pressed.
            if let Some(pane) = pane {
                this.on_pane_clicked(pane, cx);
            }
            this.focus_after_menu(pane, window, cx);
            if let ContextMenuEvent::Chosen(action) = event {
                window.dispatch_action(action.boxed_clone(), cx);
            }
            cx.notify();
        });
        window.focus(&menu.focus_handle(cx), cx);
        self.tab_menu_target = None;
        self.context_menu = Some((menu, position, pane, subscription));
        cx.notify();
    }

    /// Closes the open menu, if any, forgetting the tab it was for (so a
    /// later `SPC l x` acts on the shown one). Returns the menu's pane.
    /// Gives the keys back to the pane a menu was opened for.
    pub(super) fn focus_after_menu(&mut self, pane: Option<PaneId>, window: &mut Window, cx: &mut Context<Self>) {
        if pane.is_some() && pane == self.panel_agent() {
            self.focus_panel(window, cx);
        } else {
            self.focus_active_pane(window, cx);
        }
    }

    pub(super) fn take_menu(&mut self) -> Option<Option<PaneId>> {
        let (_, _, pane, _) = self.context_menu.take()?;
        self.tab_menu_target = None;
        Some(pane)
    }

    /// The open menu over a transparent backdrop that closes it when
    /// clicked.
    pub(super) fn render_context_menu(
        &self,
        menu: Entity<ContextMenu>,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // Any click outside the menu closes it and returns to the pane.
        let close = |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            let pane = this.take_menu().flatten();
            if let Some(pane) = pane {
                this.on_pane_clicked(pane, cx);
            }
            this.focus_after_menu(pane, window, cx);
        };
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| close(this, window, cx)),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _, window, cx| close(this, window, cx)),
            )
            .child(
                // `anchored` keeps the menu inside the window near the edges.
                anchored()
                    .position(position)
                    .snap_to_window_with_margin(px(8.0))
                    .child(
                        div()
                            // Clicks inside the menu belong to the menu.
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(menu),
                    ),
            )
            .into_any_element()
    }
}
