//! The workspace: the root view of a window.
//!
//! It owns every pane in the window and shows them according to the layout
//! kept in `nt_workspace::Views`: two views, each with its own tabs, each tab
//! a tree of splits. It handles the layout shortcuts (split, close, move
//! focus, resize, maximise, tabs, broadcast) by updating that layout and
//! re-rendering.
//!
//! The two views, switched with F8 or by clicking their names in the bar at
//! the top:
//! - **Terminals**: shells and AI agent sessions, one per tab or split;
//! - **Code**: the project's file tree (Ctrl+Shift+B) and editors.
//!
//! Opening a file from the tree shows the Code view with the file in an
//! editor beside the focused pane. The tab's existing editor is reused if
//! it has no unsaved changes, and a file that's already open is focused.
//!
//! Switching from Terminals to Code follows the terminal: the file tree
//! opens at the folder the terminal is in (`cd` somewhere, press F8). A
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
mod menus;
mod project;
mod session;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, Focusable as _,
    InteractiveElement as _, IntoElement, KeystrokeEvent, ParentElement as _, Pixels, Point,
    Render, StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window, div, px,
};
use nt_config::Config;
use nt_editor::Keymap;
use nt_editor::Position;
use nt_project::project_root_of;
use nt_syntax::SyntaxSet;
use nt_workspace::{Axis, Direction, Node, PaneId, Tabs, ViewKind, Views};

use crate::actions::{
    BalanceSplits, BroadcastAll, BroadcastOff, ClosePane, CommandPalette, FindFile, FocusDown,
    FocusLeft, FocusNextPane, FocusPane1, FocusPane2, FocusPane3, FocusPane4, FocusPane5,
    FocusPane6, FocusPane7, FocusPane8, FocusPane9, FocusPreviousPane, FocusRight, FocusUp, NewTab,
    NextTab, OpenSettings, PreviousTab, ResizeDown, ResizeLeft, ResizeRight, ResizeUp,
    RevealInTree, SearchBuffer, SearchProject, ShowCode, ShowInCode, ShowTerminals,
    SplitHorizontally, SplitVertically, SwitchBuffer, SwitchView, ToggleFileTree, ToggleFullScreen,
    ToggleKeymap, ToggleMaximize,
};
use crate::changes::ChangesView;
use crate::chrome;
use crate::context_menu::ContextMenu;
use crate::editor_view::{EditorView, EditorViewEvent};
use crate::file_tree_view::{FileTreeEvent, FileTreeView};
use crate::font::FontSettings;
use crate::leader::{self, LeaderKey, Step};
use crate::picker::{PickTarget, Picker, PickerEvent, PickerItem, PickerKind};
use crate::terminal_view::{TerminalView, TerminalViewEvent};

/// Title used when the program in a pane hasn't set one.
const DEFAULT_TITLE: &str = "next-term";

/// Width of the file tree sidebar.
const SIDEBAR_WIDTH: f32 = 260.0;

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
    /// The most recent error to show, e.g. a terminal that failed to start.
    error: Option<String>,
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
    /// The open right-click menu: the menu, where it's shown, the pane it
    /// was opened for, and our subscription to it.
    context_menu: Option<(Entity<ContextMenu>, Point<Pixels>, PaneId, Subscription)>,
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
            syntax: Arc::new(SyntaxSet::new()),
            picker: None,
            leader: None,
            leader_label: String::new(),
            leader_key: LeaderKey::parse(&config.leader_key),
            last_synced_dir: None,
            _keystroke_interceptor: keystroke_interceptor,
            error: None,
            _file_tree_subscription: file_tree_subscription,
            context_menu: None,
            theme_before_preview: None,
            session_path: None,
            last_saved_session: None,
            _autosave: None,
            _quit_hook: None,
            changes,
            showing_changes: false,
            _changes_subscription: changes_subscription,
            keymap: Keymap::parse(&config.editor.keymap).unwrap_or_default(),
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
        cx.notify();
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
            FileTreeEvent::Dismiss => self.focus_active_pane(window, cx),
        }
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

        let Some(tabs) = self.views.tabs(ViewKind::Code) else {
            let id = self.spawn_editor(path, window, cx);
            self.views.open_tab(ViewKind::Code, id);
            self.focus_active_pane(window, cx);
            return self.editor(id);
        };
        let reusable = tabs.active().tree.panes().into_iter().find(|id| {
            matches!(self.panes.get(id).map(|pane| &pane.view),
                Some(PaneView::Editor(view)) if !view.read(cx).is_modified())
        });

        let new_id = self.spawn_editor(path, window, cx);
        if let Some(tabs) = self.views.tabs_mut(ViewKind::Code) {
            let tab = tabs.active_mut();
            match reusable {
                // Put the new editor where the old one was.
                Some(old_id) => {
                    tab.focus(old_id);
                    tab.split_focused(Axis::Horizontal, new_id);
                    tab.remove(old_id);
                }
                None => tab.split_focused(Axis::Horizontal, new_id),
            }
            tab.focus(new_id);
        }
        if let Some(old_id) = reusable {
            self.panes.remove(&old_id);
        }
        self.focus_active_pane(window, cx);
        self.editor(new_id)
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

    /// Gives keyboard focus to the shown view's focused pane, and updates
    /// the window title to match it. If the view has no panes: in the Code
    /// view the file tree gets focus; the Terminals view shows a hint.
    fn focus_active_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.showing_changes {
            window.focus(&self.changes.focus_handle(cx), cx);
            return cx.notify();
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
        if self.showing_changes {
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
        let picker = cx.new(|cx| Picker::search(root, cx));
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
        let subscription = cx.subscribe_in(&picker, window, |this, _, event, window, cx| {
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
                PickerEvent::Picked(PickTarget::Project(root)) => {
                    // Opens the file finder: close this picker first, not
                    // after (that would close the new one).
                    let root = root.clone();
                    this.picker = None;
                    return this.open_project(root, window, cx);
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

    /// F8: switches between the Terminals and Code views.
    fn switch_view(&mut self, _: &SwitchView, window: &mut Window, cx: &mut Context<Self>) {
        // From the Changes view: back to where you were.
        if self.showing_changes {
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

    /// The bar at the top: the two views (the shown one highlighted), then
    /// the shown view's tabs, then a reminder of the F8 shortcut.
    fn render_view_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut bar = div()
            .flex()
            .flex_row()
            .flex_shrink_0()
            .h(chrome::TAB_BAR_HEIGHT)
            .bg(chrome::bar_background())
            .text_color(chrome::bar_text())
            .text_xs();

        for kind in ViewKind::ALL {
            let is_shown = kind == self.views.active_kind() && !self.showing_changes;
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
                    // Clicking a view's name shows it, like F8.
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
        if self.views.active_kind() == ViewKind::Code && !self.showing_changes {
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
                let title = self.pane_title(tab.focused(), cx);
                bar = bar.child(
                    div()
                        .id(("tab", index))
                        .flex()
                        .items_center()
                        .px_3()
                        .max_w(px(220.0))
                        .when(is_active, |tab| {
                            tab.bg(chrome::accent())
                                .text_color(chrome::text_on_accent())
                        })
                        .border_r_1()
                        .border_color(chrome::divider())
                        .child(div().truncate().child(title))
                        // Clicking a tab shows it.
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.update_tabs(window, cx, |tabs| tabs.select(index));
                        })),
                );
            }
        }

        bar.child(div().flex_1())
            .child(
                div()
                    .flex()
                    .items_center()
                    .px_3()
                    .text_color(chrome::hint_text())
                    .child(if self.showing_changes {
                        format!("F9 or q → back to {}", self.views.active_kind().label())
                    } else {
                        format!(
                            "Ctrl+Shift+Space or F8 → {} · F9 → Changes",
                            self.views.active_kind().other().label()
                        )
                    }),
            )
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
            ViewKind::Code => "Open a file from the tree (Enter), or F8 for the terminals.",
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

    /// Renders a layout node: a pane, or a split of child nodes.
    fn render_node(&self, node: &Node, focused: PaneId, cx: &App) -> AnyElement {
        let split = match node {
            Node::Pane(id) => return self.render_pane(*id, *id == focused, cx),
            Node::Split(split) => split,
        };

        let mut container = div().flex().size_full();
        container = match split.axis {
            Axis::Horizontal => container.flex_row(),
            Axis::Vertical => container.flex_col(),
        };
        for (index, (child, &ratio)) in split.children.iter().zip(&split.ratios).enumerate() {
            if index > 0 {
                container = container.child(render_divider(split.axis));
            }
            // A zero basis plus a grow factor equal to the ratio makes the
            // children share the space in exactly those proportions.
            container = container.child(
                div()
                    .flex_basis(px(0.0))
                    .flex_grow(ratio)
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    .child(self.render_node(child, focused, cx)),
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
        // Top to bottom: the view bar, then the shown view. The Code view
        // has the file tree on its left.
        let root = div()
            .key_context("Workspace")
            .flex()
            .flex_col()
            .size_full()
            .bg(chrome::window_background())
            .on_action(cx.listener(Self::split_horizontally))
            .on_action(cx.listener(Self::split_vertically))
            .on_action(cx.listener(Self::close_focused_pane))
            .on_action(cx.listener(Self::new_tab))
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
            .on_action(cx.listener(Self::reveal_in_tree_action))
            .on_action(cx.listener(Self::switch_project))
            .on_action(cx.listener(Self::find_folder))
            .on_action(cx.listener(Self::recent_files))
            .on_action(cx.listener(Self::project_buffers))
            .on_action(cx.listener(Self::project_tree))
            .on_action(cx.listener(Self::project_terminal))
            .on_action(cx.listener(Self::close_project_files))
            .on_action(cx.listener(Self::refresh_project))
            .on_action(cx.listener(Self::balance_splits))
            .on_action(cx.listener(Self::open_settings))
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
            .on_action(cx.listener(Self::search_buffer))
            .child(self.render_view_bar(cx));

        let mut body = div().flex().flex_row().flex_1().min_h_0();
        if self.showing_changes {
            // The Changes view replaces the panes and the tree.
            body = body.child(div().size_full().child(self.changes.clone()));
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
                        .w(px(SIDEBAR_WIDTH))
                        .h_full()
                        .child(self.file_tree.clone()),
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
                    self.render_node(tab.tree.root(), tab.focused(), cx)
                }
            }
            None => self.render_empty_view(),
        };
        main = main.child(div().flex_1().min_h_0().child(content));
        let root = root.relative().child(body.child(main));
        self.render_overlays(root, cx)
    }
}

impl Workspace {
    /// Adds what's drawn over the views: the which-key hints at the bottom,
    /// the context menu, the picker on top.
    fn render_overlays(&self, mut root: gpui::Div, cx: &mut Context<Self>) -> gpui::Div {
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
