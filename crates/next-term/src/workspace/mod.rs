//! The workspace: the root view of a window.
//!
//! It owns every pane in the window and shows them according to the layout
//! kept in `nt_workspace::Views`: two views, each with its own tabs, each tab
//! a tree of splits. It handles the layout shortcuts (split, close, move
//! focus, resize, maximise, tabs, broadcast) by updating that layout and
//! re-rendering.
//!
//! The two views, switched with Ctrl+Shift+Space or by clicking their names in the bar at
//! the top:
//! - **Terminals**: shells and AI agent sessions, one per tab or split;
//! - **Code**: the project's file tree (Ctrl+Shift+B) and editors.
//!
//! Opening a file from the tree shows the Code view with the file in an
//! editor beside the focused pane. The tab's existing editor is reused if
//! it has no unsaved changes, and a file that's already open is focused.
//!
//! Switching from Terminals to Code follows the terminal: the file tree
//! opens at the folder the terminal is in (`cd` somewhere, switch to Code). A
//! folder outside the project makes its own project (git root) the tree's.
//!
//! The workspace also owns:
//! - the Spacemacs-style **leader** (`Space` in an editor's Normal mode or
//!   in the file tree), with its which-key hints (see `leader.rs`);
//! - the **picker** popup: find file, search project, open files, search
//!   in file (see `picker.rs`).
//!
//! Who does what:
//! - `nt_workspace` decides *where* panes go (pure logic, unit-tested);
//! - this file maps pane ids to views and draws the result;
//! - each pane view (`TerminalView`, `EditorView`) handles its own keys,
//!   mouse and drawing.
//!
//! Like Terminator, each pane has a small title bar: highlighted when the
//! pane is focused and red while broadcasting.
//!
//! Larger parts live in their own files:
//! - [`session`]: saving the layout on the way out and restoring it at
//!   startup, agents included;
//! - [`menus`]: the right-click menus of terminals and editors;
//! - [`changes`]: showing the Changes view (review, stage, commit);
//! - [`project`]: the project commands (`SPC p`);
//! - [`appearance`]: switching colour themes.

mod appearance;
mod changes;
mod history;
mod menus;
mod todo;
mod invest;
mod project;
mod route;
mod session;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, DragMoveEvent, ElementId, Entity, FocusHandle, Focusable as _,
    InteractiveElement as _, IntoElement, KeystrokeEvent, ParentElement as _, Pixels, Point,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window, div, px,
};
use nt_config::Config;
use nt_editor::Keymap;
use nt_editor::Position;
use nt_project::project_root_of;
use nt_syntax::SyntaxSet;
use nt_workspace::{Axis, Direction, Node, PaneId, Tabs, ViewKind, Views};

use crate::actions::{
    AlternateFile,
    BalanceSplits, BroadcastAll, BroadcastOff, ClosePane, CommandPalette, FindFile, FocusDown,
    FocusLeft, FocusNextPane, FocusPane1, FocusPane2, FocusPane3, FocusPane4, FocusPane5,
    FocusPane6, FocusPane7, FocusPane8, FocusPane9, FocusPreviousPane, FocusRight, FocusUp, NewTab,
    NextTab, OpenSettings, PreviousTab, ResizeDown, ResizeLeft, ResizeRight, ResizeUp,
    RevealInTree, SearchBuffer, SearchProject, ShowCode, ShowInCode, ShowTerminals,
    SplitHorizontally, SplitVertically, SwitchBuffer, SwitchView, ToggleFileTree, ToggleFullScreen,
    ToggleKeymap, ToggleMaximize, OpenMenu, ShowInvestments,
};
use crate::changes::ChangesView;
use crate::history::HistoryView;
use crate::todo_view::TodoView;
use crate::invest_view::InvestView;
use crate::chrome;
use crate::context_menu::ContextMenu;
use crate::editor_view::{EditorView, EditorViewEvent};
use crate::file_tree_view::{FileTreeEvent, FileTreeView};
use crate::font::FontSettings;
use crate::leader::{self, LeaderKey, Step};
use crate::picker::{PickTarget, Picker, PickerEvent, PickerItem, PickerKind};
use crate::system_monitor::SystemMonitor;
use crate::terminal_view::{TerminalView, TerminalViewEvent};

/// Title used when the program in a pane hasn't set one.
const DEFAULT_TITLE: &str = "next-term";

/// Default width of the file tree sidebar.
const SIDEBAR_WIDTH: f32 = 260.0;
/// The narrowest the file tree can be dragged to.
const SIDEBAR_MIN_WIDTH: f32 = 120.0;
/// How much room dragging the file tree wider leaves for the panes.
const SIDEBAR_MIN_REMAINING: f32 = 200.0;
/// Width of the invisible strip over the tree's edge that can be dragged.
const SIDEBAR_HANDLE_WIDTH: f32 = 6.0;

/// What's dragged when the file tree's edge is dragged to resize it.
struct SidebarResize;

/// The kinds of view a pane can show.
#[derive(Clone)]
enum PaneView {
    Terminal(Entity<TerminalView>),
    Editor(Entity<EditorView>),
}

impl PaneView {
    /// The handle used to give this pane keyboard focus.
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self {
            PaneView::Terminal(view) => view.focus_handle(cx),
            PaneView::Editor(view) => view.focus_handle(cx),
        }
    }

    /// The text for the pane's title bar.
    fn title(&self, cx: &App) -> String {
        match self {
            PaneView::Terminal(view) => view.read(cx).title().unwrap_or(DEFAULT_TITLE).to_string(),
            PaneView::Editor(view) => view.read(cx).title(),
        }
    }

    /// The view as an element to place in the layout.
    fn element(&self) -> AnyElement {
        match self {
            PaneView::Terminal(view) => view.clone().into_any_element(),
            PaneView::Editor(view) => view.clone().into_any_element(),
        }
    }
}

/// A pane's view, plus our subscription to its events. GPUI cancels a
/// subscription when its handle is dropped, so it lives as long as the pane.
struct Pane {
    view: PaneView,
    _subscription: Subscription,
}

/// The root view of a window.
pub struct Workspace {
    /// Settings used to start new terminals.
    config: Config,
    /// The project folder: where terminals start and what the tree shows.
    project_root: PathBuf,
    /// Projects and files used recently (`SPC p p`, `SPC p r`).
    recent: nt_session::Recent,
    /// How keys work in editors: Vim or VS Code (`SPC t v` switches).
    keymap: Keymap,
    /// The Terminals and Code views: their tabs and split layouts.
    views: Views,
    /// The view for each pane in `views`.
    panes: HashMap<PaneId, Pane>,
    /// Source of new pane ids.
    next_pane_id: u64,
    /// When true, typing in any terminal goes to all of them.
    broadcasting: bool,
    /// The project file tree shown on the left.
    file_tree: Entity<FileTreeView>,
    /// Whether the file tree is shown (in the Code view; it's always shown
    /// while the Code view has no panes, since there's nothing else to see).
    file_tree_visible: bool,
    /// The file tree's width in pixels (its edge can be dragged).
    sidebar_width: f32,
    /// CPU, memory and network, at the right of the bar.
    system_monitor: Entity<SystemMonitor>,
    /// The network used for the internet, in the bar (see `route.rs`).
    route: Entity<crate::route_view::RouteView>,
    _route_subscription: Subscription,
    /// Files used, most recent first (for `SPC TAB`, the previous file).
    file_history: Vec<PathBuf>,
    /// The file last shown selected in the file tree (it follows the
    /// Code view's focused file, as VS Code's explorer does).
    tree_synced: Option<PathBuf>,
    /// The most recent error to show, e.g. a terminal that failed to start.
    error: Option<String>,
    /// The toast shown (see `toast.rs`), with a number telling toasts
    /// apart, and the timer that hides it.
    toast: Option<(crate::toast::Toast, u64)>,
    toast_task: Option<Task<()>>,
    /// Keeps our subscription to the file tree's events alive.
    _file_tree_subscription: Subscription,
    /// Syntax highlighting setup, shared by all editors (built lazily per
    /// language, so sharing avoids rebuilding it for every file).
    syntax: Arc<SyntaxSet>,
    /// The open picker popup, and our subscription to its events.
    picker: Option<(Entity<Picker>, Subscription)>,
    /// Keys typed after the leader key, while a sequence is in progress.
    leader: Option<String>,
    /// How the key that started the sequence is shown ("SPC", "Ctrl+Space").
    leader_label: String,
    /// The second leader key from the settings, which works everywhere.
    leader_key: Option<LeaderKey>,
    /// The terminal folder the file tree last followed (so switching views
    /// without a `cd` in between doesn't move the tree again).
    last_synced_dir: Option<PathBuf>,
    /// Keeps our keystroke interceptor (the leader) registered.
    _keystroke_interceptor: Subscription,
    /// The open menu (a pane's right-click menu or the bar's "Open"
    /// menu): the menu, where it's shown, the pane it was opened for (none
    /// for the bar's), and our subscription to it.
    context_menu: Option<(Entity<ContextMenu>, Point<Pixels>, Option<PaneId>, Subscription)>,
    /// The tab a tab menu was opened on (its Close… entries act on it).
    tab_menu_target: Option<usize>,
    /// While the theme picker previews themes: the theme to go back to if
    /// it's closed without choosing.
    theme_before_preview: Option<&'static str>,
    /// Where this project's session is saved (`None`: nowhere to save).
    session_path: Option<PathBuf>,
    /// The session as last written, to skip writing when nothing changed.
    last_saved_session: Option<nt_session::Session>,
    /// Saves the session every few seconds.
    _autosave: Option<Task<()>>,
    /// Saves the session when the app quits.
    _quit_hook: Option<Subscription>,
    /// The Changes view (git review / stage / commit), and whether it's
    /// shown instead of the Terminals / Code view.
    changes: Entity<ChangesView>,
    showing_changes: bool,
    _changes_subscription: Subscription,
    /// The History view (commits, like gitk), and whether it's shown.
    history: Entity<HistoryView>,
    showing_history: bool,
    /// The TODO view (tasks of TODO.md and code TODOs), and whether it's
    /// shown in place of the panes.
    todo: Entity<TodoView>,
    showing_todo: bool,
    _todo_subscription: Subscription,
    /// The Investments view, if turned on in the settings.
    invest: Option<Entity<InvestView>>,
    showing_invest: bool,
    _invest_subscription: Option<Subscription>,
    _history_subscription: Subscription,
}

impl Workspace {
    /// Builds the workspace for `project_root`: restores its saved session
    /// if there is one; otherwise the Terminals view with one terminal and
    /// an empty Code view showing the file tree.
    pub fn new(
        config: &Config,
        project_root: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let file_tree = cx.new(|cx| FileTreeView::new(&project_root, cx));
        let file_tree_subscription = cx.subscribe_in(&file_tree, window, Self::on_file_tree_event);
        let changes = cx.new(|cx| {
            ChangesView::new(&project_root, FontSettings::from_config(config), window, cx)
        });
        let changes_subscription = cx.subscribe_in(&changes, window, Self::on_changes_event);
        let history =
            cx.new(|cx| HistoryView::new(&project_root, FontSettings::from_config(config), cx));
        let history_subscription = cx.subscribe_in(&history, window, Self::on_history_event);
        let todo = cx.new(|cx| TodoView::new(&nt_project::project_root_of(&project_root), cx));
        let todo_subscription = cx.subscribe_in(&todo, window, Self::on_todo_event);
        let route = cx.new(crate::route_view::RouteView::new);
        let route_subscription = cx.subscribe_in(&route, window, Self::on_route_event);
        let invest = config
            .investments
            .enabled
            .then(|| cx.new(|cx| InvestView::new(&config.investments, cx)));
        let invest_subscription =
            invest.as_ref().map(|invest| cx.subscribe_in(invest, window, Self::on_invest_event));

        // Sees every keystroke before key bindings do, for the leader.
        let this = cx.entity().downgrade();
        let keystroke_interceptor = cx.intercept_keystrokes(move |event, window, cx| {
            if let Some(this) = this.upgrade() {
                this.update(cx, |workspace, cx| {
                    workspace.on_keystroke(event, window, cx)
                });
            }
        });

        let mut workspace = Self {
            config: config.clone(),
            project_root,
            views: Views::new(),
            panes: HashMap::new(),
            next_pane_id: 1,
            broadcasting: false,
            file_tree,
            file_tree_visible: true,
            sidebar_width: SIDEBAR_WIDTH,
            system_monitor: cx.new(|cx| SystemMonitor::new(route.clone(), cx)),
            route,
            _route_subscription: route_subscription,
            file_history: Vec::new(),
            tree_synced: None,
            syntax: Arc::new(SyntaxSet::new()),
            picker: None,
            leader: None,
            leader_label: String::new(),
            leader_key: LeaderKey::parse(&config.leader_key),
            last_synced_dir: None,
            _keystroke_interceptor: keystroke_interceptor,
            error: None,
            toast: None,
            toast_task: None,
            _file_tree_subscription: file_tree_subscription,
            context_menu: None,
            tab_menu_target: None,
            theme_before_preview: None,
            session_path: None,
            last_saved_session: None,
            _autosave: None,
            _quit_hook: None,
            changes,
            showing_changes: false,
            _changes_subscription: changes_subscription,
            history,
            showing_history: false,
            todo,
            showing_todo: false,
            _todo_subscription: todo_subscription,
            invest,
            showing_invest: false,
            _invest_subscription: invest_subscription,
            _history_subscription: history_subscription,
            keymap: Keymap::parse(&config.editor.keymap).unwrap_or(Keymap::VsCode),
            recent: nt_session::Recent::path()
                .map(|path| nt_session::Recent::load(&path))
                .unwrap_or_default(),
        };
        workspace.apply_configured_theme();
        let restored = workspace.restore_session(window, cx);
        let project = workspace.project_root.clone();
        workspace.remember(|recent| recent.add_project(&project));
        if !restored && let Some(first) = workspace.spawn_terminal(None, None, window, cx) {
            workspace.views.open_tab(ViewKind::Terminals, first);
        }
        workspace.start_autosave(window, cx);
        workspace.focus_active_pane(window, cx);
        workspace
    }

    // ----- Creating panes ---------------------------------------------------------

    /// Hands out a new, unused pane id.
    fn allocate_pane_id(&mut self) -> PaneId {
        let id = PaneId(self.next_pane_id);
        self.next_pane_id += 1;
        id
    }

    /// Starts a new terminal and registers its view. It starts in
    /// `folder` (default: the project folder); `resume` is typed into its
    /// shell once it's up (to restart an agent). Returns `None` (and
    /// records the error for display) if the terminal couldn't start.
    fn spawn_terminal(
        &mut self,
        folder: Option<&Path>,
        resume: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<PaneId> {
        let folder = folder
            .filter(|folder| folder.is_dir())
            .unwrap_or(&self.project_root)
            .to_path_buf();
        let view = match TerminalView::spawn(&self.config, &folder, resume, cx) {
            Ok(view) => view,
            Err(error) => {
                log::error!("could not start a terminal: {error:#}");
                self.error = Some(format!("Could not start a terminal: {error:#}"));
                return None;
            }
        };
        let id = self.allocate_pane_id();

        let broadcasting = self.broadcasting;
        view.update(cx, |view, _| view.set_broadcasting(broadcasting));

        let subscription = cx.subscribe_in(&view, window, move |this, _, event, window, cx| {
            this.on_terminal_event(id, event, window, cx)
        });
        self.panes.insert(
            id,
            Pane {
                view: PaneView::Terminal(view),
                _subscription: subscription,
            },
        );
        Some(id)
    }

    /// Creates an editor for `path` and registers it.
    fn spawn_editor(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> PaneId {
        self.remember(|recent| recent.add_file(&path));
        let title = self.display_path(&path);
        let font = FontSettings::from_config(&self.config);
        let syntax = self.syntax.clone();
        let show_whitespace = self.config.editor.render_whitespace;
        let keymap = self.keymap;
        let view =
            cx.new(|cx| EditorView::new(path, title, font, syntax, show_whitespace, keymap, cx));
        let id = self.allocate_pane_id();

        let subscription =
            cx.subscribe_in(
                &view,
                window,
                move |this, _, event, window, cx| match event {
                    EditorViewEvent::Focused => this.on_pane_clicked(id, cx),
                    EditorViewEvent::TitleChanged => cx.notify(),
                    EditorViewEvent::Close => this.close_pane(id, window, cx),
                    EditorViewEvent::ContextMenu(position) => {
                        this.show_editor_menu(id, *position, window, cx)
                    }
                    EditorViewEvent::Notify(toast) => this.show_toast(toast.clone(), cx),
                },
            );
        self.panes.insert(
            id,
            Pane {
                view: PaneView::Editor(view),
                _subscription: subscription,
            },
        );
        id
    }

    /// `path` relative to the project folder, for titles.
    fn display_path(&self, path: &Path) -> String {
        path.strip_prefix(&self.project_root)
            .unwrap_or(path)
            .display()
            .to_string()
    }

    // ----- Events from panes and the file tree -------------------------------------

    /// Reacts to something that happened in terminal pane `id`.
    fn on_terminal_event(
        &mut self,
        id: PaneId,
        event: &TerminalViewEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            TerminalViewEvent::TitleChanged => cx.notify(),
            TerminalViewEvent::Focused => self.on_pane_clicked(id, cx),
            TerminalViewEvent::BroadcastInput(bytes) => {
                for view in self.other_terminals(id) {
                    view.read(cx).write_input(bytes.clone());
                }
            }
            TerminalViewEvent::BroadcastPaste(text) => {
                for view in self.other_terminals(id) {
                    view.read(cx).paste_text(text);
                }
            }
            TerminalViewEvent::Exited => self.close_pane(id, window, cx),
            TerminalViewEvent::ContextMenu(position) => {
                self.show_terminal_menu(id, *position, window, cx)
            }
        }
    }

    /// A pane was clicked: it becomes its tab's focused pane.
    fn on_pane_clicked(&mut self, id: PaneId, cx: &mut Context<Self>) {
        if let Some(kind) = self.views.view_of(id)
            && let Some(tabs) = self.views.tabs_mut(kind)
        {
            tabs.active_mut().focus(id);
        }
        self.note_file_used(id, cx);
        cx.notify();
    }

    /// If pane `id` is an editor, puts its file first in the history.
    /// Selects the Code view's focused file in the file tree (expanding
    /// its folders and scrolling to it), when it changed: opening a file,
    /// switching tabs or panes, `SPC TAB`... The tree doesn't take the
    /// focus. Files outside the tree's project (or ignored) are skipped.
    fn sync_tree_with_file(&mut self, cx: &mut Context<Self>) {
        if self.views.active_kind() != ViewKind::Code || self.in_full_view() {
            return;
        }
        let path = self
            .views
            .tabs(ViewKind::Code)
            .map(|tabs| tabs.active().focused())
            .and_then(|id| self.editor(id))
            .map(|view| view.read(cx).path().to_path_buf());
        if path == self.tree_synced {
            return;
        }
        self.tree_synced = path.clone();
        if let Some(path) = path {
            self.file_tree.update(cx, |tree, cx| {
                tree.reveal(&path, cx);
            });
        }
    }

    fn note_file_used(&mut self, id: PaneId, cx: &App) {
        let Some(PaneView::Editor(view)) = self.panes.get(&id).map(|pane| &pane.view) else {
            return;
        };
        let path = view.read(cx).path().to_path_buf();
        if self.file_history.first() == Some(&path) {
            return;
        }
        self.file_history.retain(|old| *old != path);
        self.file_history.insert(0, path);
        self.file_history.truncate(50);
    }

    /// `SPC TAB`: back to the file used before this one (Spacemacs'
    /// "last buffer"); again to come back. It's reopened if it was closed.
    fn alternate_file(&mut self, _: &AlternateFile, window: &mut Window, cx: &mut Context<Self>) {
        let current = self
            .views
            .tabs(ViewKind::Code)
            .map(|tabs| tabs.active().focused())
            .and_then(|id| self.editor(id))
            .map(|view| view.read(cx).path().to_path_buf());
        // The most recent file that isn't the one shown and still exists.
        let previous = self
            .file_history
            .iter()
            .find(|path| Some(*path) != current.as_ref() && path.is_file())
            .cloned();
        match previous {
            Some(path) => {
                self.hide_changes(window, cx);
                self.open_file(path, window, cx);
            }
            None => {
                self.error = Some("No previous file".into());
                cx.notify();
            }
        }
    }

    /// Reacts to the file tree: open a file, or hand focus back.
    fn on_file_tree_event(
        &mut self,
        _: &Entity<FileTreeView>,
        event: &FileTreeEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            FileTreeEvent::OpenFile(path) => {
                self.open_file(path.clone(), window, cx);
            }
            FileTreeEvent::OpenDiff(path) => {
                if let Some(editor) = self.open_file(path.clone(), window, cx) {
                    editor.update(cx, |editor, cx| editor.show_diff(cx));
                }
            }
            FileTreeEvent::Dismiss => self.focus_active_pane(window, cx),
            FileTreeEvent::OpenTerminal(folder) => {
                if let Some(id) = self.spawn_terminal(Some(folder), None, window, cx) {
                    self.views.open_tab(ViewKind::Terminals, id);
                    self.show_view(ViewKind::Terminals, window, cx);
                }
            }
            FileTreeEvent::Renamed { from, to } => self.follow_rename(from, to, cx),
            FileTreeEvent::Deleted(_) => cx.notify(),
            FileTreeEvent::Notify(toast) => self.show_toast(toast.clone(), cx),
        }
    }

    /// A file or folder moved from `from` to `to`: editors of files in it
    /// follow (saving goes to the new place), and so does the history.
    fn follow_rename(&mut self, from: &Path, to: &Path, cx: &mut Context<Self>) {
        let editors: Vec<Entity<EditorView>> = self
            .panes
            .values()
            .filter_map(|pane| match &pane.view {
                PaneView::Editor(view) => Some(view.clone()),
                PaneView::Terminal(_) => None,
            })
            .collect();
        for view in editors {
            let old = view.read(cx).path().to_path_buf();
            let Ok(rest) = old.strip_prefix(from) else { continue };
            let new = if rest.as_os_str().is_empty() { to.to_path_buf() } else { to.join(rest) };
            let display = self.display_path(&new);
            view.update(cx, |view, cx| view.set_path(new.clone(), display, cx));
        }
        for path in &mut self.file_history {
            if let Ok(rest) = path.strip_prefix(from) {
                *path = if rest.as_os_str().is_empty() { to.to_path_buf() } else { to.join(rest) };
            }
        }
        cx.notify();
    }

    /// Shows `path` in the Code view and returns its editor:
    /// - if an editor (in any Code tab) already shows it, focus that one;
    /// - if the Code view has no panes, the editor becomes its first tab;
    /// - else, if the active tab has an editor without unsaved changes,
    ///   replace it;
    /// - else, open a new editor to the right of the focused pane.
    fn open_file(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<EditorView>> {
        self.views.show(ViewKind::Code);

        if let Some((id, view)) = self.find_editor(&path, cx) {
            if let Some(tabs) = self.views.tabs_mut(ViewKind::Code)
                && let Some(index) = tabs.tab_of(id)
            {
                tabs.select(index);
                tabs.active_mut().focus(id);
            }
            self.focus_active_pane(window, cx);
            return Some(view);
        }

        // Like VS Code: each file opened gets its own tab (with a × to
        // close it), so several files stay open side by side in the bar.
        let id = self.spawn_editor(path, window, cx);
        self.views.open_tab(ViewKind::Code, id);
        self.focus_active_pane(window, cx);
        self.editor(id)
    }

    /// Closes tab `index` of the shown view, with all its panes. An editor
    /// with unsaved changes stops it the first time (showing a warning);
    /// closing again confirms.
    fn close_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tabs) = self.views.active_tabs() else { return };
        let Some(tab) = tabs.iter().nth(index) else { return };
        let panes = tab.tree.panes();
        for &id in &panes {
            if let Some(PaneView::Editor(view)) = self.panes.get(&id).map(|pane| &pane.view) {
                let view = view.clone();
                if !view.update(cx, |view, cx| view.request_close(cx)) {
                    // Show the file that has unsaved changes.
                    self.update_tabs(window, cx, |tabs| {
                        tabs.select(index);
                        tabs.active_mut().focus(id);
                    });
                    return;
                }
            }
        }
        for id in panes {
            self.close_pane(id, window, cx);
        }
        cx.notify();
    }

    /// A tab's name in the bar, and whether it has unsaved changes: for a
    /// file, its name (VS Code style); otherwise the pane's title.
    fn tab_label(&self, id: PaneId, cx: &App) -> (String, bool) {
        match self.panes.get(&id).map(|pane| &pane.view) {
            Some(PaneView::Editor(view)) => {
                let view = view.read(cx);
                let name = view
                    .path()
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| view.title());
                (name, view.is_modified())
            }
            _ => (self.pane_title(id, cx), false),
        }
    }

    /// Opens a picked file, at its line if it has one.
    fn open_target(&mut self, target: PickTarget, window: &mut Window, cx: &mut Context<Self>) {
        let PickTarget::File { path, position } = target else {
            return;
        };
        let Some(editor) = self.open_file(path, window, cx) else {
            return;
        };
        if let Some((line, column)) = position {
            editor.update(cx, |editor, cx| {
                editor.go_to(Position::new(line, column), cx)
            });
        }
    }

    /// The Code view's editor showing `path`, if any.
    fn find_editor(&self, path: &Path, cx: &App) -> Option<(PaneId, Entity<EditorView>)> {
        let tabs = self.views.tabs(ViewKind::Code)?;
        tabs.all_panes()
            .into_iter()
            .find_map(|id| match self.editor(id) {
                Some(view) if view.read(cx).path() == path => Some((id, view)),
                _ => None,
            })
    }

    /// The editor in pane `id`, if it is one.
    fn editor(&self, id: PaneId) -> Option<Entity<EditorView>> {
        match self.panes.get(&id).map(|pane| &pane.view) {
            Some(PaneView::Editor(view)) => Some(view.clone()),
            _ => None,
        }
    }

    /// The terminal views of every pane except `id` (broadcast targets).
    fn other_terminals(&self, id: PaneId) -> Vec<Entity<TerminalView>> {
        self.panes
            .iter()
            .filter(|(pane_id, _)| **pane_id != id)
            .filter_map(|(_, pane)| match &pane.view {
                PaneView::Terminal(view) => Some(view.clone()),
                PaneView::Editor(_) => None,
            })
            .collect()
    }

    // ----- Focus and closing -----------------------------------------------------------

    /// Whether a view filling the window is shown (Changes, History, TODO)
    /// instead of the Terminals or Code view.
    fn in_full_view(&self) -> bool {
        self.showing_changes || self.showing_history || self.showing_todo || self.showing_invest
    }

    /// Gives keyboard focus to the shown view's focused pane, and updates
    /// the window title to match it. If the view has no panes: in the Code
    /// view the file tree gets focus; the Terminals view shows a hint.
    fn focus_active_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.showing_changes {
            window.focus(&self.changes.focus_handle(cx), cx);
            return cx.notify();
        }
        if self.showing_history {
            window.focus(&self.history.focus_handle(cx), cx);
            return cx.notify();
        }
        if self.showing_todo {
            window.focus(&self.todo.focus_handle(cx), cx);
            return cx.notify();
        }
        if self.showing_invest
            && let Some(invest) = &self.invest
        {
            window.focus(&invest.focus_handle(cx), cx);
            return cx.notify();
        }
        if let Some(id) = self.views.focused_pane() {
            self.note_file_used(id, cx);
        }
        let pane = self.views.focused_pane().and_then(|id| self.panes.get(&id));
        match pane {
            Some(pane) => {
                window.focus(&pane.view.focus_handle(cx), cx);
                window.set_window_title(&pane.view.title(cx));
            }
            None if self.views.active_kind() == ViewKind::Code => {
                window.focus(&self.file_tree.focus_handle(cx), cx);
                window.set_window_title(DEFAULT_TITLE);
            }
            None => window.set_window_title(DEFAULT_TITLE),
        }
        cx.notify();
    }

    /// Shows view `kind`. An empty Terminals view gets a fresh terminal,
    /// so switching to it always lands somewhere you can type. Going from
    /// Terminals to Code opens the file tree where the terminal is.
    fn show_view(&mut self, kind: ViewKind, window: &mut Window, cx: &mut Context<Self>) {
        if self.in_full_view() {
            self.hide_changes(window, cx);
        }
        let previous = self.views.active_kind();
        self.views.show(kind);
        if kind == ViewKind::Terminals
            && self.views.tabs(kind).is_none()
            && let Some(id) = self.spawn_terminal(None, None, window, cx)
        {
            self.views.open_tab(kind, id);
        }
        let followed_terminal = previous == ViewKind::Terminals
            && kind == ViewKind::Code
            && self.follow_terminal_directory(window, cx);
        if !followed_terminal {
            self.focus_active_pane(window, cx);
        }
        cx.notify();
    }

    /// Opens the file tree at the folder the Terminals view's focused
    /// terminal is in, and focuses it there. If the folder is outside the
    /// tree's project, the tree switches to the folder's own project (its
    /// git root, or the folder itself).
    ///
    /// Returns false (changing nothing) if the folder is unknown or hasn't
    /// changed since last time, so going back and forth doesn't lose your
    /// place in the Code view.
    fn follow_terminal_directory(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let terminal = self
            .views
            .tabs(ViewKind::Terminals)
            .map(|tabs| tabs.active().focused())
            .and_then(|id| match self.panes.get(&id).map(|pane| &pane.view) {
                Some(PaneView::Terminal(view)) => Some(view.clone()),
                _ => None,
            });
        let Some(folder) = terminal.and_then(|view| view.read(cx).working_directory()) else {
            return false;
        };
        if self.last_synced_dir.as_ref() == Some(&folder) {
            return false;
        }
        self.last_synced_dir = Some(folder.clone());

        let in_tree = self
            .file_tree
            .read(cx)
            .root()
            .is_some_and(|root| folder.starts_with(root));
        if !in_tree {
            self.set_project_root(project_root_of(&folder), cx);
        }
        self.file_tree
            .update(cx, |tree, cx| tree.reveal(&folder, cx));
        self.file_tree_visible = true;
        window.focus(&self.file_tree.focus_handle(cx), cx);
        window.set_window_title(&self.display_path(&folder));
        true
    }

    /// Removes pane `id`. When the last pane of both views goes, the app
    /// quits (Terminator closes its window the same way). When the
    /// Terminals view empties, the Code view is shown instead.
    fn close_pane(&mut self, id: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        self.views.remove_pane(id);
        // Dropping the view ends its terminal session, if it has one.
        self.panes.remove(&id);
        if self.views.is_empty() {
            return cx.quit();
        }
        if self.views.active_tabs().is_none() && self.views.active_kind() == ViewKind::Terminals {
            self.views.show(ViewKind::Code);
        }
        self.focus_active_pane(window, cx);
    }

    // ----- Leader keys ----------------------------------------------------------

    /// Sees every keystroke before key bindings and views do. Collects
    /// leader sequences, started by `Space` where Space isn't text (an
    /// editor in Normal mode, the file tree) or by the second leader key
    /// (Ctrl+Space by default) anywhere, terminals included.
    fn on_keystroke(
        &mut self,
        event: &KeystrokeEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keystroke = &event.keystroke;
        if keystroke.is_modifier_key() {
            return;
        }
        let modifiers = keystroke.modifiers;
        let plain = !modifiers.control && !modifiers.alt && !modifiers.platform;

        // Escape closes the popup on top (finder, menu) wherever the focus
        // is: a click or a terminal can take the focus away from the popup,
        // and Escape must still close it rather than reach the pane.
        if self.leader.is_none()
            && keystroke.key == "escape"
            && plain
            && self.close_overlay(window, cx)
        {
            cx.stop_propagation();
            return;
        }

        let second_leader = self
            .leader_key
            .as_ref()
            .filter(|leader_key| leader_key.matches(keystroke))
            .map(|leader_key| leader_key.label().to_string());

        let Some(sequence) = &mut self.leader else {
            // Not in a sequence: Space where it's free, or the second
            // leader key anywhere, starts one (not over a popup picker).
            let space_is_free = event.context_stack.iter().any(|context| {
                context.contains("vim_normal")
                    || context.contains("FileTree")
                    || context.contains("ChangesList")
                    || context.contains("HistoryList")
            });
            let space_starts = plain && keystroke.key == "space" && space_is_free;
            if self.picker.is_none() && (space_starts || second_leader.is_some()) {
                self.leader = Some(String::new());
                self.leader_label = second_leader.unwrap_or_else(|| "SPC".to_string());
                cx.stop_propagation();
                cx.notify();
            }
            return;
        };

        // The second leader key pressed twice: the program in the focused
        // pane gets it (like tmux's prefix key). Not stopping the
        // keystroke lets it go on to the focused view.
        if second_leader.is_some() && sequence.is_empty() {
            self.leader = None;
            cx.notify();
            return;
        }

        // In a sequence: every key belongs to it.
        cx.stop_propagation();
        let key = if keystroke.key == "space" {
            Some(' ')
        } else if keystroke.key == "tab" {
            Some('\t')
        } else {
            keystroke
                .key_char
                .as_deref()
                .and_then(|text| text.chars().next())
        };
        let cancel = keystroke.key == "escape" || (modifiers.control && keystroke.key == "g");
        if cancel {
            self.leader = None;
        } else if keystroke.key == "backspace" {
            // Step back one key; at the start, leave the sequence.
            if sequence.pop().is_none() {
                self.leader = None;
            }
        } else if let Some(ch) = key.filter(|_| plain) {
            sequence.push(ch);
            match leader::lookup(sequence) {
                Step::Pending => {}
                Step::Run(binding) => {
                    self.leader = None;
                    // Goes to the focused view, then up to the workspace,
                    // exactly like the action's shortcut would.
                    window.dispatch_action((binding.action)(), cx);
                }
                Step::Unbound => {
                    log::debug!(
                        "{} {} is not bound",
                        self.leader_label,
                        leader::spaced(sequence)
                    );
                    self.leader = None;
                }
            }
        } else {
            // Any other combination (e.g. Ctrl+X) abandons the sequence.
            self.leader = None;
        }
        cx.notify();
    }

    /// Closes the open picker, or else the open menu, and returns to the
    /// pane. Returns false if neither was open.
    fn close_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.picker.take().is_some() {
            self.end_theme_preview(cx);
        } else if let Some(pane) = self.take_menu() {
            if let Some(pane) = pane {
                self.on_pane_clicked(pane, cx);
            }
        } else {
            return false;
        }
        self.focus_active_pane(window, cx);
        true
    }

    // ----- Commands only reachable through the leader -------------------------

    /// `SPC t v` (or a click on the editor's mode): switches every editor
    /// between Vim and VS Code keys.
    fn toggle_keymap(&mut self, _: &ToggleKeymap, _: &mut Window, cx: &mut Context<Self>) {
        self.keymap = self.keymap.other();
        let keymap = self.keymap;
        for pane in self.panes.values() {
            if let PaneView::Editor(view) = &pane.view {
                view.update(cx, |view, cx| view.set_keymap(keymap, cx));
            }
        }
        cx.notify();
    }

    /// Shows the focused editor's file in the file tree.
    fn reveal_in_tree_action(
        &mut self,
        _: &RevealInTree,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.views.focused_pane().and_then(|id| self.editor(id)) else {
            return;
        };
        let path = view.read(cx).path().to_path_buf();
        self.reveal_in_tree(&path, window, cx);
    }

    /// `SPC SPC` / `SPC ?`: every leader command in a searchable list.
    fn command_palette(&mut self, _: &CommandPalette, window: &mut Window, cx: &mut Context<Self>) {
        let picker = cx.new(Picker::commands);
        self.show_picker_entity(picker, window, cx);
    }

    /// `SPC w =`: gives every split of the shown tab equal sizes.
    fn balance_splits(&mut self, _: &BalanceSplits, window: &mut Window, cx: &mut Context<Self>) {
        self.update_tabs(window, cx, |tabs| tabs.active_mut().tree.equalize());
    }

    /// `SPC f e d`: opens the settings file, creating an empty one (with a
    /// pointer to the documentation) if there's none yet.
    fn open_settings(&mut self, _: &OpenSettings, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = nt_config::Config::default_path() else {
            return;
        };
        if !path.exists() {
            let created = path
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| {
                    std::fs::write(
                        &path,
                        "# next-term settings: see the README's \"Settings\" section.\n\
                         # Changes apply when next-term starts.\n",
                    )
                });
            if let Err(error) = created {
                log::warn!("couldn't create {}: {error}", path.display());
                return;
            }
        }
        self.open_file(path, window, cx);
    }

    /// `SPC 1` ... `SPC 9`: focuses the n-th pane of the shown tab (in
    /// reading order: left to right, top to bottom).
    fn focus_pane_number(&mut self, number: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.update_tabs(window, cx, |tabs| {
            let tab = tabs.active_mut();
            if let Some(&pane) = tab.tree.panes().get(number - 1) {
                tab.focus(pane);
            }
        });
    }

    // ----- Picker ---------------------------------------------------------------

    /// `SPC p f`: fuzzy-find a file in the project.
    fn find_file(&mut self, _: &FindFile, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.project_root.clone();
        let picker = cx.new(|cx| Picker::files(root, cx));
        self.show_picker_entity(picker, window, cx);
    }

    /// `SPC /`: search text in every project file.
    fn search_project(&mut self, _: &SearchProject, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.project_root.clone();
        // Text selected in the focused editor is what's looked for.
        let selected = self
            .views
            .active_tabs()
            .map(|tabs| tabs.active().focused())
            .and_then(|id| self.panes.get(&id))
            .and_then(|pane| match &pane.view {
                PaneView::Editor(view) => view.read(cx).selected_search_text(),
                PaneView::Terminal(_) => None,
            });
        let picker = cx.new(|cx| Picker::search(root, selected, cx));
        self.show_picker_entity(picker, window, cx);
    }

    /// `SPC b b`: jump to one of the open files.
    fn switch_buffer(&mut self, _: &SwitchBuffer, window: &mut Window, cx: &mut Context<Self>) {
        self.show_buffers(None, window, cx);
    }

    /// Lists the open files (only those inside `within`, if given).
    fn show_buffers(&mut self, within: Option<&Path>, window: &mut Window, cx: &mut Context<Self>) {
        let mut items: Vec<PickerItem> = self
            .panes
            .values()
            .filter_map(|pane| match &pane.view {
                PaneView::Editor(view) => {
                    let view = view.read(cx);
                    if within.is_some_and(|folder| !view.path().starts_with(folder)) {
                        return None;
                    }
                    Some(PickerItem {
                        label: view.title(),
                        detail: String::new(),
                        target: PickTarget::File {
                            path: view.path().to_path_buf(),
                            position: None,
                        },
                    })
                }
                PaneView::Terminal(_) => None,
            })
            .collect();
        items.sort_by(|a, b| a.label.cmp(&b.label));
        let picker = cx.new(|cx| Picker::items(PickerKind::Buffers, items, cx));
        self.show_picker_entity(picker, window, cx);
    }

    /// `SPC s s`: search the lines of the focused editor's file.
    fn search_buffer(&mut self, _: &SearchBuffer, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = self.views.focused_pane().and_then(|id| self.editor(id)) else {
            return;
        };
        let (path, text) = {
            let view = view.read(cx);
            (view.path().to_path_buf(), view.text())
        };
        let Some(text) = text else { return };
        let picker = cx.new(|cx| Picker::lines(path, text, cx));
        self.show_picker_entity(picker, window, cx);
    }

    /// Shows `picker` on top of everything and gives it the keyboard.
    fn show_picker_entity(
        &mut self,
        picker: Entity<Picker>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let subscription = cx.subscribe_in(&picker, window, |this, picker, event, window, cx| {
            match event {
                PickerEvent::Previewed(PickTarget::Theme(name)) => {
                    this.preview_theme(name, cx);
                    return; // The picker stays open.
                }
                PickerEvent::Previewed(_) => return,
                PickerEvent::Picked(PickTarget::Theme(name)) => {
                    this.theme_before_preview = None;
                    this.apply_theme(name, cx);
                    this.focus_active_pane(window, cx);
                }
                PickerEvent::Picked(PickTarget::Command(index)) => {
                    this.focus_active_pane(window, cx);
                    // Runs in the focused pane, like typing its keys.
                    let binding = &leader::BINDINGS[*index];
                    window.dispatch_action((binding.action)(), cx);
                }
                PickerEvent::Picked(PickTarget::Folder(folder)) => {
                    this.reveal_in_tree(&folder.clone(), window, cx);
                }
                // The project header's list: switch and show the tree.
                PickerEvent::Picked(PickTarget::Project(root))
                    if picker.read(cx).kind() == PickerKind::ProjectList =>
                {
                    let root = root.clone();
                    this.picker = None;
                    if root != this.project_root {
                        this.set_project_root(root.clone(), cx);
                        let name = root.file_name().map_or_else(|| root.display().to_string(), |name| name.to_string_lossy().into_owned());
                        this.show_toast(crate::toast::Toast::done(format!("Project: {name}")), cx);
                    }
                    this.reveal_in_tree(&root, window, cx);
                    return;
                }
                PickerEvent::Picked(PickTarget::OpenFolder) => {
                    this.picker = None;
                    return this.open_folder(&crate::actions::OpenFolder, window, cx);
                }
                PickerEvent::Picked(PickTarget::Project(root)) => {
                    // Opens the file finder: close this picker first, not
                    // after (that would close the new one).
                    let root = root.clone();
                    this.picker = None;
                    return this.open_project(root, window, cx);
                }
                // A recent file of another project: switch to that
                // project too (like opening it with `SPC f o`).
                PickerEvent::Picked(PickTarget::File { path, .. })
                    if picker.read(cx).kind() == PickerKind::RecentFilesEverywhere =>
                {
                    this.open_path(path.clone(), window, cx);
                }
                PickerEvent::Picked(target) => this.open_target(target.clone(), window, cx),
                PickerEvent::Dismissed => {
                    this.end_theme_preview(cx);
                    this.focus_active_pane(window, cx);
                }
            }
            this.picker = None;
            cx.notify();
        });
        window.focus(&picker.focus_handle(cx), cx);
        self.picker = Some((picker, subscription));
        cx.notify();
    }

    // ----- Action handlers ----------------------------------------------------
    //
    // Each runs when its shortcut is pressed (see `actions.rs`), changes the
    // layout, then moves keyboard focus to wherever focus ended up.

    /// The folder of the focused pane: a terminal's current folder, or an
    /// editor's file's folder. New terminals start there, as in Terminator.
    fn focused_folder(&self, cx: &App) -> Option<PathBuf> {
        let pane = self.panes.get(&self.views.focused_pane()?)?;
        match &pane.view {
            PaneView::Terminal(view) => view.read(cx).working_directory(),
            PaneView::Editor(view) => view.read(cx).path().parent().map(Path::to_path_buf),
        }
    }

    /// Splits the focused pane and starts a terminal in the new half, in
    /// the focused pane's folder. (In a view with no panes, the terminal
    /// becomes its first tab.)
    fn split(&mut self, axis: Axis, window: &mut Window, cx: &mut Context<Self>) {
        let folder = self.focused_folder(cx);
        let Some(new_pane) = self.spawn_terminal(folder.as_deref(), None, window, cx) else {
            return cx.notify(); // Show the error.
        };
        match self.views.active_tabs_mut() {
            Some(tabs) => tabs.active_mut().split_focused(axis, new_pane),
            None => self.views.open_tab(self.views.active_kind(), new_pane),
        }
        self.focus_active_pane(window, cx);
    }

    fn split_horizontally(
        &mut self,
        _: &SplitHorizontally,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Terminator's "horizontal split" puts one pane above the other,
        // i.e. a horizontal divider: our panes are stacked vertically.
        self.split(Axis::Vertical, window, cx);
    }

    fn split_vertically(
        &mut self,
        _: &SplitVertically,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A vertical divider: panes side by side.
        self.split(Axis::Horizontal, window, cx);
    }

    fn close_focused_pane(&mut self, _: &ClosePane, window: &mut Window, cx: &mut Context<Self>) {
        let Some(focused) = self.views.focused_pane() else {
            return;
        };
        // An editor with unsaved changes asks for confirmation first.
        if let Some(PaneView::Editor(view)) = self.panes.get(&focused).map(|pane| &pane.view) {
            let view = view.clone();
            if !view.update(cx, |view, cx| view.request_close(cx)) {
                return;
            }
        }
        self.close_pane(focused, window, cx);
    }

    /// Opens a new tab with a terminal in the shown view: in the Terminals
    /// view, that's where you start another agent session.
    fn new_tab(&mut self, _: &NewTab, window: &mut Window, cx: &mut Context<Self>) {
        let folder = self.focused_folder(cx);
        let Some(pane) = self.spawn_terminal(folder.as_deref(), None, window, cx) else {
            return cx.notify();
        };
        self.views.open_tab(self.views.active_kind(), pane);
        self.focus_active_pane(window, cx);
    }

    /// Ctrl+Shift+Space: switches between the Terminals and Code views.
    fn switch_view(&mut self, _: &SwitchView, window: &mut Window, cx: &mut Context<Self>) {
        // From the Changes or History view: back to where you were.
        if self.in_full_view() {
            return self.hide_changes(window, cx);
        }
        self.show_view(self.views.active_kind().other(), window, cx);
    }

    fn show_terminals(&mut self, _: &ShowTerminals, window: &mut Window, cx: &mut Context<Self>) {
        self.show_view(ViewKind::Terminals, window, cx);
    }

    fn show_code(&mut self, _: &ShowCode, window: &mut Window, cx: &mut Context<Self>) {
        self.show_view(ViewKind::Code, window, cx);
    }

    /// Opens the folder of the focused terminal in the Code view, even if
    /// the tree already followed it before.
    fn show_in_code(&mut self, _: &ShowInCode, window: &mut Window, cx: &mut Context<Self>) {
        if self.views.active_kind() == ViewKind::Terminals {
            self.last_synced_dir = None;
            self.show_view(ViewKind::Code, window, cx);
        }
    }

    fn next_tab(&mut self, _: &NextTab, window: &mut Window, cx: &mut Context<Self>) {
        self.update_tabs(window, cx, |tabs| tabs.select_next());
    }

    fn previous_tab(&mut self, _: &PreviousTab, window: &mut Window, cx: &mut Context<Self>) {
        self.update_tabs(window, cx, |tabs| tabs.select_previous());
    }

    fn focus_left(&mut self, _: &FocusLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_direction(Direction::Left, window, cx);
    }

    fn focus_right(&mut self, _: &FocusRight, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_direction(Direction::Right, window, cx);
    }

    fn focus_up(&mut self, _: &FocusUp, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_direction(Direction::Up, window, cx);
    }

    fn focus_down(&mut self, _: &FocusDown, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_direction(Direction::Down, window, cx);
    }

    fn focus_direction(
        &mut self,
        direction: Direction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.update_tabs(window, cx, |tabs| {
            let tab = tabs.active_mut();
            // While maximised only one pane is visible; moving would focus
            // an invisible pane.
            if !tab.zoomed {
                tab.focus_direction(direction);
            }
        });
    }

    fn focus_next_pane(&mut self, _: &FocusNextPane, window: &mut Window, cx: &mut Context<Self>) {
        self.update_tabs(window, cx, |tabs| tabs.active_mut().focus_next());
    }

    fn focus_previous_pane(
        &mut self,
        _: &FocusPreviousPane,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.update_tabs(window, cx, |tabs| tabs.active_mut().focus_previous());
    }

    fn resize_left(&mut self, _: &ResizeLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.update_tabs(window, cx, |tabs| {
            tabs.active_mut().resize_focused(Direction::Left);
        });
    }

    fn resize_right(&mut self, _: &ResizeRight, window: &mut Window, cx: &mut Context<Self>) {
        self.update_tabs(window, cx, |tabs| {
            tabs.active_mut().resize_focused(Direction::Right);
        });
    }

    fn resize_up(&mut self, _: &ResizeUp, window: &mut Window, cx: &mut Context<Self>) {
        self.update_tabs(window, cx, |tabs| {
            tabs.active_mut().resize_focused(Direction::Up);
        });
    }

    fn resize_down(&mut self, _: &ResizeDown, window: &mut Window, cx: &mut Context<Self>) {
        self.update_tabs(window, cx, |tabs| {
            tabs.active_mut().resize_focused(Direction::Down);
        });
    }

    fn toggle_maximize(&mut self, _: &ToggleMaximize, window: &mut Window, cx: &mut Context<Self>) {
        self.update_tabs(window, cx, |tabs| {
            let tab = tabs.active_mut();
            tab.zoomed = !tab.zoomed;
        });
    }

    fn broadcast_all(&mut self, _: &BroadcastAll, _: &mut Window, cx: &mut Context<Self>) {
        self.set_broadcasting(true, cx);
    }

    fn broadcast_off(&mut self, _: &BroadcastOff, _: &mut Window, cx: &mut Context<Self>) {
        self.set_broadcasting(false, cx);
    }

    fn toggle_full_screen(
        &mut self,
        _: &ToggleFullScreen,
        window: &mut Window,
        _: &mut Context<Self>,
    ) {
        window.toggle_fullscreen();
    }

    /// Ctrl+Shift+B: hidden → show and focus the tree; shown but not
    /// focused → focus it; shown and focused → hide it and go back to the
    /// panes.
    fn toggle_file_tree(
        &mut self,
        _: &ToggleFileTree,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_file_tree_visibility(window, cx);
    }

    /// Shows or hides the file tree, like VS Code's Ctrl+B (also `SPC f t`
    /// and the "Files" button). Shown, it gets the focus. From the
    /// Terminals view it switches to the Code view, where the tree lives.
    fn toggle_file_tree_visibility(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tree_focus = self.file_tree.focus_handle(cx);
        let in_code_view = self.views.active_kind() == ViewKind::Code;
        let has_panes = self.views.active_tabs().is_some();
        // Hiding the tree only makes sense if there are panes to show.
        if in_code_view && has_panes && self.file_tree_visible {
            self.file_tree_visible = false;
            self.focus_active_pane(window, cx);
        } else {
            self.views.show(ViewKind::Code);
            self.file_tree_visible = true;
            window.focus(&tree_focus, cx);
        }
        cx.notify();
    }

    /// Turns broadcasting on or off in every terminal.
    fn set_broadcasting(&mut self, broadcasting: bool, cx: &mut Context<Self>) {
        self.broadcasting = broadcasting;
        for pane in self.panes.values() {
            if let PaneView::Terminal(view) = &pane.view {
                view.update(cx, |view, _| view.set_broadcasting(broadcasting));
            }
        }
        cx.notify();
    }

    /// Applies `change` to the shown view's tabs, then re-focuses and
    /// redraws.
    fn update_tabs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Tabs),
    ) {
        if let Some(tabs) = self.views.active_tabs_mut() {
            change(tabs);
            self.focus_active_pane(window, cx);
        }
    }

    // ----- Rendering ------------------------------------------------------------

    /// The title shown for a pane.
    fn pane_title(&self, id: PaneId, cx: &App) -> String {
        self.panes
            .get(&id)
            .map(|pane| pane.view.title(cx))
            .unwrap_or_else(|| DEFAULT_TITLE.to_string())
    }

    /// The bar at the top: the "Open" button, the views (the shown one
    /// highlighted), then the shown view's tabs, then a reminder of the
    /// keys that switch views.
    fn render_view_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut bar = div()
            .flex()
            .flex_row()
            .flex_shrink_0()
            .h(chrome::TAB_BAR_HEIGHT)
            .bg(chrome::bar_background())
            .text_color(chrome::bar_text())
            .text_xs();

        // "Open": a folder (the project) or a file, with the mouse; its
        // menu is the same as Ctrl+Alt+O's.
        bar = bar
            .child(
                div()
                    .id("open-menu")
                    .flex()
                    .items_center()
                    .px_3()
                    .cursor_pointer()
                    .text_color(chrome::view_active())
                    .hover(|button| button.bg(chrome::divider()))
                    .child("Open ▾")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_menu(&OpenMenu, window, cx);
                    })),
            )
            .child(render_divider(Axis::Horizontal));

        for kind in ViewKind::ALL {
            let is_shown = kind == self.views.active_kind()
                && !self.in_full_view();
            bar = bar.child(
                div()
                    .id(kind.label())
                    .flex()
                    .items_center()
                    .px_3()
                    .when(is_shown, |pill| {
                        pill.bg(chrome::view_active())
                            .text_color(chrome::text_on_accent())
                    })
                    .child(self.view_label(kind, cx))
                    // Clicking a view's name shows it.
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.show_view(kind, window, cx);
                    })),
            );
        }
        // The Changes view (git), with how many files changed.
        let change_count = self.file_tree.read(cx).change_count();
        bar = bar.child(
            div()
                .id("changes-view")
                .flex()
                .items_center()
                .px_3()
                .when(self.showing_changes, |pill| {
                    pill.bg(chrome::view_active())
                        .text_color(chrome::text_on_accent())
                })
                .child(if change_count > 0 {
                    format!("Changes · {change_count}")
                } else {
                    "Changes".to_string()
                })
                .on_click(cx.listener(|this, _, window, cx| {
                    if this.showing_changes {
                        this.hide_changes(window, cx);
                    } else {
                        this.show_changes(window, cx);
                    }
                })),
        );

        // In the Code view: a button showing / hiding the file tree.
        // The History view (commits, like gitk).
        bar = bar.child(
            div()
                .id("history-view")
                .flex()
                .items_center()
                .px_3()
                .when(self.showing_history, |pill| {
                    pill.bg(chrome::view_active())
                        .text_color(chrome::text_on_accent())
                })
                .child("History")
                .on_click(cx.listener(|this, _, window, cx| {
                    if this.showing_history {
                        this.hide_changes(window, cx);
                    } else {
                        this.show_history(None, window, cx);
                    }
                })),
        );
        // The TODO view, with how many are overdue (in red).
        let overdue = self.todo.read(cx).overdue_count();
        bar = bar.child(
            div()
                .id("todo-view")
                .flex()
                .items_center()
                .gap_1()
                .px_3()
                .when(self.showing_todo, |pill| {
                    pill.bg(chrome::view_active())
                        .text_color(chrome::text_on_accent())
                })
                .child("TODO")
                .when(overdue > 0, |pill| {
                    pill.child(
                        div()
                            .px_1()
                            .rounded_sm()
                            .bg(crate::syntax_theme::removed())
                            .text_color(chrome::text_on_accent())
                            .child(format!("{overdue} overdue")),
                    )
                })
                .on_click(cx.listener(|this, _, window, cx| {
                    if this.showing_todo {
                        this.hide_changes(window, cx);
                    } else {
                        this.show_todo(window, cx);
                    }
                })),
        );
        // The Investments view, if on: today's change (a percentage only,
        // never an amount) and price alerts.
        if let Some(invest) = &self.invest {
            let (day_change, alerts) = invest.read(cx).bar_status();
            bar = bar.child(
                div()
                    .id("invest-view")
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_3()
                    .when(self.showing_invest, |pill| {
                        pill.bg(chrome::view_active())
                            .text_color(chrome::text_on_accent())
                    })
                    .child("Invest")
                    .when_some(day_change, |pill, change| {
                        let color = if change >= 0.0 {
                            crate::syntax_theme::added()
                        } else {
                            crate::syntax_theme::removed()
                        };
                        pill.child(
                            div()
                                .when(!self.showing_invest, |text| text.text_color(color))
                                .child(nt_invest::format_percent(change)),
                        )
                    })
                    .when(alerts > 0, |pill| {
                        pill.child(
                            div()
                                .px_1()
                                .rounded_sm()
                                .bg(crate::syntax_theme::modified())
                                .text_color(chrome::text_on_accent())
                                .child(format!("⚠ {alerts}")),
                        )
                    })
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.toggle_investments(&ShowInvestments, window, cx);
                    }))
                    // Right-click: a menu to hide the tab.
                    .on_mouse_down(
                        gpui::MouseButton::Right,
                        cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                            this.invest_pill_menu(event.position, window, cx);
                        }),
                    ),
            );
        }

        if self.views.active_kind() == ViewKind::Code
            && !self.in_full_view()
        {
            let tree_shown = self.file_tree_visible || self.views.active_tabs().is_none();
            bar = bar.child(render_divider(Axis::Horizontal)).child(
                div()
                    .id("toggle-file-tree")
                    .flex()
                    .items_center()
                    .px_3()
                    .cursor_pointer()
                    .text_color(if tree_shown {
                        chrome::view_active()
                    } else {
                        chrome::hint_text()
                    })
                    .child(if tree_shown { "▣ Files" } else { "□ Files" })
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.toggle_file_tree_visibility(window, cx);
                    })),
            );
        }
        bar = bar.child(render_divider(Axis::Horizontal));

        if let Some(tabs) = self.views.active_tabs() {
            for (index, tab) in tabs.iter().enumerate() {
                let is_active = index == tabs.active_index();
                let (title, modified) = self.tab_label(tab.focused(), cx);
                let full_title = self.pane_title(tab.focused(), cx);
                let group = SharedString::from(format!("tab-{index}"));
                let text = if is_active {
                    chrome::text_on_accent()
                } else {
                    chrome::bar_text()
                };
                // The close button, as in VS Code: × on the active tab and
                // when the tab is hovered; ● for unsaved changes, which turns
                // into × when the button itself is hovered.
                let button_group = SharedString::from(format!("close-tab-{index}"));
                let transparent = gpui::transparent_black();
                let mark = |symbol: &'static str| div().absolute().child(symbol);
                let cross = mark("×")
                    .when(!is_active || modified, |cross| cross.text_color(transparent))
                    .when(!modified, |cross| {
                        cross.group_hover(group.clone(), |cross| cross.text_color(text))
                    })
                    .group_hover(button_group.clone(), |cross| cross.text_color(text));
                let close = div()
                    .id(("close-tab", index))
                    .group(button_group.clone())
                    .relative()
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(16.0))
                    .h(px(16.0))
                    .rounded_sm()
                    .flex_shrink_0()
                    .hover(|button| button.bg(chrome::divider()))
                    .when(modified, |button| {
                        button.child(
                            mark("●").group_hover(button_group.clone(), |dot| {
                                dot.text_color(transparent)
                            }),
                        )
                    })
                    .child(cross)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.close_tab(index, window, cx);
                    }));
                bar = bar.child(
                    div()
                        .id(("tab", index))
                        .group(group)
                        .flex()
                        .items_center()
                        .gap_1()
                        .pl_3()
                        .pr_1()
                        .max_w(px(240.0))
                        .text_color(text)
                        .when(is_active, |tab| tab.bg(chrome::accent()))
                        .border_r_1()
                        .border_color(chrome::divider())
                        .tooltip(move |_, cx| {
                            cx.new(|_| TabTooltip(full_title.clone())).into()
                        })
                        .child(div().truncate().child(title))
                        .child(close)
                        // Clicking a tab shows it; a middle-click closes it.
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.update_tabs(window, cx, |tabs| tabs.select(index));
                        }))
                        .on_mouse_up(
                            gpui::MouseButton::Middle,
                            cx.listener(move |this, _, window, cx| {
                                this.close_tab(index, window, cx);
                            }),
                        )
                        // Right-click: Close, Close others, ... Close all.
                        .on_mouse_down(
                            gpui::MouseButton::Right,
                            cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                                cx.stop_propagation();
                                this.tab_menu(index, event.position, window, cx);
                            }),
                        ),
                );
            }
        }

        bar.child(div().flex_1())
            .child(
                div()
                    .flex()
                    .items_center()
                    .px_3()
                    .min_w_0()
                    .flex_shrink(1.0)
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_color(chrome::hint_text())
                    .child({
                        // Alt+1/2/3 (Cmd on macOS) go straight to a view.
                        let view_key = if cfg!(target_os = "macos") { "Cmd" } else { "Alt" };
                        let back = if self.showing_changes {
                            format!("F9 or q → {}", self.views.active_kind().label())
                        } else if self.showing_history {
                            format!("F10 or q → {}", self.views.active_kind().label())
                        } else if self.showing_todo {
                            format!("F12 or q → {}", self.views.active_kind().label())
                        } else if self.showing_invest {
                            format!("q → {}", self.views.active_kind().label())
                        } else {
                            format!(
                                "Ctrl+Shift+Space → {}",
                                self.views.active_kind().other().label()
                            )
                        };
                        format!(
                            "{view_key}+1 Terminals · {view_key}+2 Code · {view_key}+3 Changes · \
                             {back} · Ctrl+Alt+O Open"
                        )
                    }),
            )
            .child(render_divider(Axis::Horizontal))
            .child(self.route.clone())
            .child(self.system_monitor.clone())
            .into_any_element()
    }

    /// A view's name in the bar; the Code view also names its project.
    fn view_label(&self, kind: ViewKind, cx: &App) -> String {
        let project = self
            .file_tree
            .read(cx)
            .root()
            .and_then(Path::file_name)
            .map(|name| name.to_string_lossy().into_owned());
        match (kind, project) {
            (ViewKind::Code, Some(project)) => format!("Code · {project}"),
            _ => kind.label().to_string(),
        }
    }

    /// What an empty view shows instead of panes.
    fn render_empty_view(&self) -> AnyElement {
        let hint = match self.views.active_kind() {
            ViewKind::Terminals => "No terminals. Ctrl+Shift+T opens one.",
            ViewKind::Code => "Open a file from the tree (Enter), or Ctrl+Shift+Space for the terminals.",
        };
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .text_color(chrome::hint_text())
            .child(hint)
            .into_any_element()
    }

    /// Renders a layout node: a pane, or a split of child nodes. `path` is
    /// where the node is in the tree (see `PaneTree::set_divider`).
    fn render_node(
        &self,
        node: &Node,
        focused: PaneId,
        path: Vec<usize>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let split = match node {
            Node::Pane(id) => return self.render_pane(*id, *id == focused, cx),
            Node::Split(split) => split,
        };

        let mut container = div().flex().size_full();
        container = match split.axis {
            Axis::Horizontal => container.flex_row(),
            Axis::Vertical => container.flex_col(),
        };
        // While one of this split's dividers is dragged, it follows the
        // mouse (as a share of the split's size).
        let axis = split.axis;
        let own_path = path.clone();
        container = container.on_drag_move(cx.listener(
            move |this, event: &DragMoveEvent<DividerDrag>, _, cx| {
                let drag = event.drag(cx);
                if drag.path != own_path {
                    return;
                }
                let divider = drag.divider;
                let (mouse, start, size) = match axis {
                    Axis::Horizontal => {
                        (event.event.position.x, event.bounds.origin.x, event.bounds.size.width)
                    }
                    Axis::Vertical => {
                        (event.event.position.y, event.bounds.origin.y, event.bounds.size.height)
                    }
                };
                if f32::from(size) <= 0.0 {
                    return;
                }
                let position = f32::from(mouse - start) / f32::from(size);
                if let Some(tabs) = this.views.active_tabs_mut()
                    && tabs.active_mut().tree.set_divider(&own_path, divider, position)
                {
                    cx.notify();
                }
            },
        ));
        let mut before = 0.0;
        for (index, (child, &ratio)) in split.children.iter().zip(&split.ratios).enumerate() {
            if index > 0 {
                // Double-clicking a divider shares the space of the two
                // panes next to it equally.
                let middle = before - split.ratios[index - 1] / 2.0 + ratio / 2.0;
                container = container.child(render_split_divider(
                    split.axis,
                    &path,
                    index - 1,
                    middle,
                    cx,
                ));
            }
            before += ratio;
            let mut child_path = path.clone();
            child_path.push(index);
            // A zero basis plus a grow factor equal to the ratio makes the
            // children share the space in exactly those proportions.
            container = container.child(
                div()
                    .flex_basis(px(0.0))
                    .flex_grow(ratio)
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    .child(self.render_node(child, focused, child_path, cx)),
            );
        }
        container.into_any_element()
    }

    /// One pane: a Terminator-style title bar above the pane's view.
    fn render_pane(&self, id: PaneId, is_focused: bool, cx: &App) -> AnyElement {
        let Some(pane) = self.panes.get(&id) else {
            return div().into_any_element();
        };
        let is_terminal = matches!(pane.view, PaneView::Terminal(_));
        let (background, text) = if self.broadcasting && is_terminal {
            (chrome::broadcast(), chrome::text_on_accent())
        } else if is_focused {
            (chrome::accent(), chrome::text_on_accent())
        } else {
            (chrome::bar_background(), chrome::bar_text())
        };
        let title_bar = div()
            .flex()
            .items_center()
            .flex_shrink_0()
            .h(chrome::TITLE_BAR_HEIGHT)
            .px_2()
            .bg(background)
            .text_color(text)
            .text_xs()
            .child(div().truncate().child(pane.view.title(cx)));

        div()
            .flex()
            .flex_col()
            .size_full()
            .child(title_bar)
            .child(div().flex_1().min_h_0().child(pane.view.element()))
            .into_any_element()
    }
}

/// The tooltip of a tab in the bar: the file's full path (or the pane's
/// title).
pub(super) struct TabTooltip(String);

impl Render for TabTooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .text_xs()
            .bg(chrome::bar_background())
            .text_color(chrome::bar_text())
            .border_1()
            .border_color(chrome::divider())
            .rounded_sm()
            .child(self.0.clone())
    }
}

/// What's dragged when a divider between split panes is dragged: which
/// split (its path in the tree) and which of its dividers.
struct DividerDrag {
    path: Vec<usize>,
    divider: usize,
}

/// How wide the invisible strip over a pane divider is, to grab it.
const DIVIDER_HANDLE_SIZE: f32 = 6.0;

/// The line between two panes of a split, with a wider invisible strip
/// over it that can be dragged to resize them. `middle` is where the
/// divider goes on a double-click (halfway between its neighbours).
fn render_split_divider(
    axis: Axis,
    path: &[usize],
    divider: usize,
    middle: f32,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let offset = px((f32::from(chrome::DIVIDER_THICKNESS) - DIVIDER_HANDLE_SIZE) / 2.0);
    let id = ElementId::Name(format!("divider-{path:?}-{divider}").into());
    let handle = div().id(id).absolute();
    let handle = match axis {
        Axis::Horizontal => handle
            .top_0()
            .bottom_0()
            .left(offset)
            .w(px(DIVIDER_HANDLE_SIZE))
            .cursor_col_resize(),
        Axis::Vertical => handle
            .left_0()
            .right_0()
            .top(offset)
            .h(px(DIVIDER_HANDLE_SIZE))
            .cursor_row_resize(),
    };
    let drag = DividerDrag {
        path: path.to_vec(),
        divider,
    };
    let click_path = path.to_vec();
    let handle = handle
        .on_drag(drag, |_, _, _, cx| {
            cx.stop_propagation();
            cx.new(|_| gpui::Empty)
        })
        .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
            if event.click_count() == 2
                && let Some(tabs) = this.views.active_tabs_mut()
                && tabs.active_mut().tree.set_divider(&click_path, divider, middle)
            {
                cx.notify();
            }
        }));
    let line = div().flex_shrink_0().relative().bg(chrome::divider());
    match axis {
        Axis::Horizontal => line.w(chrome::DIVIDER_THICKNESS).h_full(),
        Axis::Vertical => line.h(chrome::DIVIDER_THICKNESS).w_full(),
    }
    // Drawn after the panes, so the strip is above them on both sides.
    .child(gpui::deferred(handle))
    .into_any_element()
}

/// The line between two split children.
fn render_divider(axis: Axis) -> AnyElement {
    let line = div().flex_shrink_0().bg(chrome::divider());
    match axis {
        Axis::Horizontal => line.w(chrome::DIVIDER_THICKNESS).h_full(),
        Axis::Vertical => line.h(chrome::DIVIDER_THICKNESS).w_full(),
    }
    .into_any_element()
}

/// Spacemacs' "which-key": a panel at the bottom listing the keys that
/// can follow the leader keys typed so far.
fn render_leader_hints(label: &str, sequence: &str) -> AnyElement {
    let typed = format!("{label} {}", leader::spaced(sequence));
    let mut grid = div().flex().flex_wrap().gap_x_6().gap_y_1();
    for (key, description) in leader::hints(sequence) {
        let is_group = description.starts_with('+');
        grid = grid.child(
            div()
                .flex()
                .gap_2()
                .w(px(220.0))
                .child(
                    div()
                        .text_color(chrome::accent())
                        .child(leader::key_name(key)),
                )
                .child(
                    div()
                        .text_color(if is_group {
                            chrome::view_active()
                        } else {
                            chrome::bar_text()
                        })
                        .child(description),
                ),
        );
    }
    div()
        .absolute()
        .bottom_0()
        .left_0()
        .right_0()
        .flex()
        .flex_col()
        .gap_1()
        .p_3()
        .bg(chrome::bar_background())
        .border_t_1()
        .border_color(chrome::accent())
        .text_sm()
        .child(
            div()
                .text_color(chrome::hint_text())
                .child(format!("{typed}-  (Esc cancels, Backspace goes back)")),
        )
        .child(grid)
        .into_any_element()
}

impl Render for Workspace {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_tree_with_file(cx);
        // Top to bottom: the view bar, then the shown view. The Code view
        // has the file tree on its left.
        // In VS Code mode, while the Code view is shown, its shortcuts
        // (Ctrl+P, Ctrl+Shift+P, ...) work wherever the focus is in it:
        // with no file open, in the file tree, ... (see actions.rs).
        let mut context = gpui::KeyContext::default();
        context.add("Workspace");
        if self.keymap == Keymap::VsCode {
            context.add("vscode");
        }
        if self.views.active_kind() == ViewKind::Code
            && !self.in_full_view()
        {
            context.add("code_view");
        }
        let root = div()
            .key_context(context)
            .flex()
            .flex_col()
            .size_full()
            .bg(chrome::window_background())
            .on_action(cx.listener(Self::split_horizontally))
            .on_action(cx.listener(Self::split_vertically))
            .on_action(cx.listener(Self::close_focused_pane))
            .on_action(cx.listener(Self::new_tab))
            .on_action(cx.listener(Self::close_tab_action))
            .on_action(cx.listener(Self::close_other_tabs))
            .on_action(cx.listener(Self::close_tabs_to_the_right))
            .on_action(cx.listener(Self::close_all_tabs))
            .on_action(cx.listener(Self::copy_tab_file_name))
            .on_action(cx.listener(Self::next_tab))
            .on_action(cx.listener(Self::previous_tab))
            .on_action(cx.listener(Self::focus_left))
            .on_action(cx.listener(Self::focus_right))
            .on_action(cx.listener(Self::focus_up))
            .on_action(cx.listener(Self::focus_down))
            .on_action(cx.listener(Self::focus_next_pane))
            .on_action(cx.listener(Self::focus_previous_pane))
            .on_action(cx.listener(Self::resize_left))
            .on_action(cx.listener(Self::resize_right))
            .on_action(cx.listener(Self::resize_up))
            .on_action(cx.listener(Self::resize_down))
            .on_action(cx.listener(Self::toggle_maximize))
            .on_action(cx.listener(Self::broadcast_all))
            .on_action(cx.listener(Self::broadcast_off))
            .on_action(cx.listener(Self::toggle_full_screen))
            .on_action(cx.listener(Self::toggle_file_tree))
            .on_action(cx.listener(Self::switch_view))
            .on_action(cx.listener(Self::show_terminals))
            .on_action(cx.listener(Self::show_code))
            .on_action(cx.listener(Self::show_in_code))
            .on_action(cx.listener(Self::select_theme))
            .on_action(cx.listener(Self::next_theme))
            .on_action(cx.listener(Self::command_palette))
            .on_action(cx.listener(Self::toggle_keymap))
            .on_action(cx.listener(Self::toggle_changes))
            .on_action(cx.listener(Self::toggle_history))
            .on_action(cx.listener(Self::toggle_todo))
            .on_action(cx.listener(Self::toggle_investments))
            .on_action(cx.listener(Self::toggle_investments_tab))
            .on_action(cx.listener(Self::choose_internet_route))
            .on_action(cx.listener(Self::use_internet_route))
            .on_action(cx.listener(Self::turn_network_card))
            .on_action(cx.listener(|this, _: &crate::actions::ShowChangedFiles, window, cx| {
                // The Code view with the sidebar on its Changes list.
                if this.in_full_view() {
                    this.hide_changes(window, cx);
                }
                this.views.show(ViewKind::Code);
                this.file_tree_visible = true;
                this.file_tree.update(cx, |tree, cx| tree.show_changes(true, cx));
                window.focus(&this.file_tree.focus_handle(cx), cx);
                cx.notify();
            }))
            .on_action(cx.listener(Self::file_history))
            .on_action(cx.listener(Self::reveal_in_tree_action))
            .on_action(cx.listener(Self::switch_project))
            .on_action(cx.listener(Self::find_folder))
            .on_action(cx.listener(Self::recent_files))
            .on_action(cx.listener(Self::recent_files_everywhere))
            .on_action(cx.listener(Self::project_buffers))
            .on_action(cx.listener(Self::project_tree))
            .on_action(cx.listener(Self::project_terminal))
            .on_action(cx.listener(Self::close_project_files))
            .on_action(cx.listener(Self::refresh_project))
            .on_action(cx.listener(Self::balance_splits))
            .on_action(cx.listener(Self::open_settings))
            .on_action(cx.listener(Self::open_menu))
            .on_action(cx.listener(Self::open_folder))
            .on_action(cx.listener(Self::open_file_dialog))
            .on_action(cx.listener(|this, _: &FocusPane1, w, cx| this.focus_pane_number(1, w, cx)))
            .on_action(cx.listener(|this, _: &FocusPane2, w, cx| this.focus_pane_number(2, w, cx)))
            .on_action(cx.listener(|this, _: &FocusPane3, w, cx| this.focus_pane_number(3, w, cx)))
            .on_action(cx.listener(|this, _: &FocusPane4, w, cx| this.focus_pane_number(4, w, cx)))
            .on_action(cx.listener(|this, _: &FocusPane5, w, cx| this.focus_pane_number(5, w, cx)))
            .on_action(cx.listener(|this, _: &FocusPane6, w, cx| this.focus_pane_number(6, w, cx)))
            .on_action(cx.listener(|this, _: &FocusPane7, w, cx| this.focus_pane_number(7, w, cx)))
            .on_action(cx.listener(|this, _: &FocusPane8, w, cx| this.focus_pane_number(8, w, cx)))
            .on_action(cx.listener(|this, _: &FocusPane9, w, cx| this.focus_pane_number(9, w, cx)))
            .on_action(cx.listener(Self::find_file))
            .on_action(cx.listener(Self::search_project))
            .on_action(cx.listener(Self::switch_buffer))
            .on_action(cx.listener(Self::alternate_file))
            .on_action(cx.listener(Self::search_buffer))
            .child(self.render_view_bar(cx));

        let mut body = div().flex().flex_row().flex_1().min_h_0().relative();
        if self.showing_changes {
            // The Changes view replaces the panes and the tree.
            body = body.child(div().size_full().child(self.changes.clone()));
            return self.render_overlays(root.relative().child(body), cx);
        }
        if self.showing_history {
            body = body.child(div().size_full().child(self.history.clone()));
            return self.render_overlays(root.relative().child(body), cx);
        }
        if self.showing_todo {
            body = body.child(div().size_full().child(self.todo.clone()));
            return self.render_overlays(root.relative().child(body), cx);
        }
        if self.showing_invest
            && let Some(invest) = &self.invest
        {
            body = body.child(div().size_full().child(invest.clone()));
            return self.render_overlays(root.relative().child(body), cx);
        }
        let tabs = self.views.active_tabs();
        let show_tree = self.views.active_kind() == ViewKind::Code
            && (self.file_tree_visible || tabs.is_none());
        if show_tree {
            body = body
                .child(
                    div()
                        .flex_shrink_0()
                        .w(px(self.sidebar_width))
                        .h_full()
                        .flex()
                        .flex_col()
                        .child(self.render_project_header(cx))
                        // The tree fills what's left under the header (a box
                        // with a definite size, so its list gets a height).
                        .child(
                            div()
                                .flex_1()
                                .min_h_0()
                                .relative()
                                .child(div().absolute().top_0().left_0().size_full().child(self.file_tree.clone())),
                        ),
                )
                .child(render_divider(Axis::Horizontal));
        }

        // The main column: error line, then the active tab.
        let mut main = div().flex().flex_col().flex_1().min_w_0().h_full();
        if let Some(error) = &self.error {
            main = main.child(
                div()
                    .flex_shrink_0()
                    .p_2()
                    .text_xs()
                    .text_color(chrome::error_text())
                    .child(error.clone()),
            );
        }
        let content = match tabs {
            Some(tabs) => {
                let tab = tabs.active();
                if tab.zoomed {
                    // Maximised: only the focused pane, filling the tab.
                    self.render_pane(tab.focused(), true, cx)
                } else {
                    self.render_node(tab.tree.root(), tab.focused(), Vec::new(), cx)
                }
            }
            None => self.render_empty_view(),
        };
        main = main.child(div().flex_1().min_h_0().child(content));
        body = body.child(main);
        if show_tree {
            // Added last so it's above the panes next to the edge.
            body = body.child(self.render_sidebar_handle(cx));
        }
        let root = root.relative().child(body);
        self.render_overlays(root, cx)
    }
}

impl Workspace {
    /// The strip over the file tree's right edge: drag it to make the tree
    /// narrower or wider; double-click it to go back to the default width.
    fn render_sidebar_handle(&self, cx: &mut Context<Self>) -> AnyElement {
        let edge = self.sidebar_width + f32::from(chrome::DIVIDER_THICKNESS) / 2.0;
        div()
            .id("file-tree-resize")
            .absolute()
            .top_0()
            .bottom_0()
            .left(px(edge - SIDEBAR_HANDLE_WIDTH / 2.0))
            .w(px(SIDEBAR_HANDLE_WIDTH))
            .cursor_col_resize()
            .on_drag(SidebarResize, |_, _, _, cx| {
                cx.stop_propagation();
                cx.new(|_| gpui::Empty)
            })
            .on_drag_move(cx.listener(
                |this, event: &DragMoveEvent<SidebarResize>, window, cx| {
                    let window_width = f32::from(window.viewport_size().width);
                    let max = (window_width - SIDEBAR_MIN_REMAINING).max(SIDEBAR_MIN_WIDTH);
                    let width = f32::from(event.event.position.x).clamp(SIDEBAR_MIN_WIDTH, max);
                    if width != this.sidebar_width {
                        this.sidebar_width = width;
                        cx.notify();
                    }
                },
            ))
            .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                if event.click_count() == 2 {
                    this.sidebar_width = SIDEBAR_WIDTH;
                    cx.notify();
                }
            }))
            .into_any_element()
    }

    /// Adds what's drawn over the views: the which-key hints at the bottom,
    /// the context menu, the picker on top.
    /// Shows `toast` for a moment (replacing the one shown).
    fn show_toast(&mut self, toast: crate::toast::Toast, cx: &mut Context<Self>) {
        let number = self.toast.as_ref().map_or(0, |(_, number)| number + 1);
        let duration = toast.duration();
        self.toast = Some((toast, number));
        self.toast_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(duration).await;
            let _ = this.update(cx, |this, cx| {
                if this.toast.as_ref().is_some_and(|(_, shown)| *shown == number) {
                    this.toast = None;
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    fn render_overlays(&self, mut root: gpui::Div, cx: &mut Context<Self>) -> gpui::Div {
        // A toast in the bottom-right corner, above the status line.
        if let Some((toast, _)) = &self.toast {
            root = root.child(
                div()
                    .absolute()
                    .bottom(px(36.0))
                    .right(px(16.0))
                    .child(toast.render()),
            );
        }
        // Overlays: the which-key hints at the bottom, the picker on top.
        if let Some(sequence) = &self.leader {
            root = root.child(render_leader_hints(&self.leader_label, sequence));
        }
        if let Some((menu, position, _, _)) = &self.context_menu {
            root = root.child(self.render_context_menu(menu.clone(), *position, cx));
        }
        if let Some((picker, _)) = &self.picker {
            root = root.child(
                div()
                    .absolute()
                    .top(px(60.0))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(picker.clone()),
            );
        }
        root
    }
}
