//! The workspace: the root view of a window.
//!
//! It owns every pane in the window and shows them according to the layout
//! kept in `nt_workspace::Tabs` (tabs, each a tree of splits). It handles the
//! layout shortcuts (split, close, move focus, resize, maximise, tabs,
//! broadcast) by updating that layout and re-rendering.
//!
//! On the left is the project's file tree (toggled with Ctrl+Shift+B).
//! Opening a file shows it in an editor pane beside the focused pane. The
//! tab's existing editor is reused if it has no unsaved changes, and a file
//! that's already open is simply focused.
//!
//! Who does what:
//! - `nt_workspace` decides *where* panes go (pure logic, unit-tested);
//! - this file maps pane ids to views and draws the result;
//! - each pane view (`TerminalView`, `EditorView`) handles its own keys,
//!   mouse and drawing.
//!
//! Like Terminator, each pane has a small title bar: highlighted when the
//! pane is focused and red while broadcasting.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, Focusable as _,
    InteractiveElement as _, IntoElement, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px,
};
use nt_config::Config;
use nt_syntax::SyntaxSet;
use nt_workspace::{Axis, Direction, Node, PaneId, Tabs};

use crate::actions::{
    BroadcastAll, BroadcastOff, ClosePane, FocusDown, FocusLeft, FocusNextPane, FocusPreviousPane,
    FocusRight, FocusUp, NewTab, NextTab, PreviousTab, ResizeDown, ResizeLeft, ResizeRight,
    ResizeUp, SplitHorizontally, SplitVertically, ToggleFileTree, ToggleFullScreen, ToggleMaximize,
};
use crate::chrome;
use crate::editor_view::{EditorView, EditorViewEvent};
use crate::file_tree_view::{FileTreeEvent, FileTreeView};
use crate::font::FontSettings;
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
    /// Tabs and their split layouts. `None` only if the very first terminal
    /// failed to start (we then show the error instead of crashing).
    tabs: Option<Tabs>,
    /// The view for each pane in `tabs`.
    panes: HashMap<PaneId, Pane>,
    /// Source of new pane ids.
    next_pane_id: u64,
    /// When true, typing in any terminal goes to all of them.
    broadcasting: bool,
    /// The project file tree shown on the left.
    file_tree: Entity<FileTreeView>,
    /// Whether the file tree is shown.
    file_tree_visible: bool,
    /// The most recent error to show, e.g. a terminal that failed to start.
    error: Option<String>,
    /// Keeps our subscription to the file tree's events alive.
    _file_tree_subscription: Subscription,
    /// Syntax highlighting setup, shared by all editors (built lazily per
    /// language, so sharing avoids rebuilding it for every file).
    syntax: Arc<SyntaxSet>,
}

impl Workspace {
    /// Builds the workspace for `project_root`, with the file tree and one
    /// tab holding one terminal.
    pub fn new(
        config: &Config,
        project_root: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let file_tree = cx.new(|cx| FileTreeView::new(&project_root, cx));
        let file_tree_subscription = cx.subscribe_in(&file_tree, window, Self::on_file_tree_event);

        let mut workspace = Self {
            config: config.clone(),
            project_root,
            tabs: None,
            panes: HashMap::new(),
            next_pane_id: 1,
            broadcasting: false,
            file_tree,
            file_tree_visible: true,
            syntax: Arc::new(SyntaxSet::new()),
            error: None,
            _file_tree_subscription: file_tree_subscription,
        };
        if let Some(first) = workspace.spawn_terminal(window, cx) {
            workspace.tabs = Some(Tabs::new(first));
            workspace.focus_active_pane(window, cx);
        }
        workspace
    }

    // ----- Creating panes ---------------------------------------------------------

    /// Hands out a new, unused pane id.
    fn allocate_pane_id(&mut self) -> PaneId {
        let id = PaneId(self.next_pane_id);
        self.next_pane_id += 1;
        id
    }

    /// Starts a new terminal and registers its view. Returns `None` (and
    /// records the error for display) if the terminal couldn't start.
    fn spawn_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<PaneId> {
        let view = match TerminalView::spawn(&self.config, &self.project_root, cx) {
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
        let title = self.display_path(&path);
        let font = FontSettings::from_config(&self.config);
        let syntax = self.syntax.clone();
        let view = cx.new(|cx| EditorView::new(path, title, font, syntax, cx));
        let id = self.allocate_pane_id();

        let subscription =
            cx.subscribe_in(
                &view,
                window,
                move |this, _, event, window, cx| match event {
                    EditorViewEvent::Focused => this.on_pane_clicked(id, cx),
                    EditorViewEvent::TitleChanged => cx.notify(),
                    EditorViewEvent::Close => this.close_pane(id, window, cx),
                    EditorViewEvent::ToggleFileTree => this.toggle_file_tree_visibility(window, cx),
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
        }
    }

    /// A pane was clicked: it becomes its tab's focused pane.
    fn on_pane_clicked(&mut self, id: PaneId, cx: &mut Context<Self>) {
        if let Some(tabs) = &mut self.tabs {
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
            FileTreeEvent::OpenFile(path) => self.open_file(path.clone(), window, cx),
            FileTreeEvent::Dismiss => self.focus_active_pane(window, cx),
        }
    }

    /// Shows `path` in the active tab:
    /// - if an editor in the tab already shows it, focus that editor;
    /// - else, if the tab has an editor without unsaved changes, replace
    ///   its file;
    /// - else, open a new editor to the right of the focused pane.
    fn open_file(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tabs) = &self.tabs else { return };
        let editors: Vec<(PaneId, Entity<EditorView>)> = tabs
            .active()
            .tree
            .panes()
            .into_iter()
            .filter_map(|id| match self.panes.get(&id).map(|pane| &pane.view) {
                Some(PaneView::Editor(view)) => Some((id, view.clone())),
                _ => None,
            })
            .collect();

        let already_open = editors
            .iter()
            .find(|(_, view)| view.read(cx).path() == path);
        let reusable = editors
            .iter()
            .find(|(_, view)| !view.read(cx).is_modified());

        let target = match (already_open, reusable) {
            (Some((id, _)), _) => *id,
            (None, Some((old_id, _))) => {
                // Replace the unmodified editor with a new one for `path`.
                let old_id = *old_id;
                let new_id = self.spawn_editor(path, window, cx);
                if let Some(tabs) = &mut self.tabs {
                    let tab = tabs.active_mut();
                    tab.focus(old_id);
                    tab.split_focused(Axis::Horizontal, new_id);
                    tab.remove(old_id);
                }
                self.panes.remove(&old_id);
                new_id
            }
            (None, None) => {
                let id = self.spawn_editor(path, window, cx);
                if let Some(tabs) = &mut self.tabs {
                    tabs.active_mut().split_focused(Axis::Horizontal, id);
                }
                id
            }
        };
        if let Some(tabs) = &mut self.tabs {
            tabs.active_mut().focus(target);
        }
        self.focus_active_pane(window, cx);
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

    /// Gives keyboard focus to the active tab's focused pane, and updates the
    /// window title to match it.
    fn focus_active_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tabs) = &self.tabs else { return };
        let Some(pane) = self.panes.get(&tabs.active().focused()) else {
            return;
        };
        window.focus(&pane.view.focus_handle(cx), cx);
        window.set_window_title(&pane.view.title(cx));
        cx.notify();
    }

    /// Removes pane `id`. When the last pane goes, the app quits (Terminator
    /// closes its window the same way).
    fn close_pane(&mut self, id: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tabs) = &mut self.tabs else { return };
        let window_still_has_panes = tabs.remove_pane(id);
        // Dropping the view ends its terminal session, if it has one.
        self.panes.remove(&id);
        if window_still_has_panes {
            self.focus_active_pane(window, cx);
        } else {
            cx.quit();
        }
    }

    // ----- Action handlers ----------------------------------------------------
    //
    // Each runs when its shortcut is pressed (see `actions.rs`), changes the
    // layout, then moves keyboard focus to wherever focus ended up.

    /// Splits the focused pane and starts a terminal in the new half.
    fn split(&mut self, axis: Axis, window: &mut Window, cx: &mut Context<Self>) {
        let Some(new_pane) = self.spawn_terminal(window, cx) else {
            return cx.notify(); // Show the error.
        };
        if let Some(tabs) = &mut self.tabs {
            tabs.active_mut().split_focused(axis, new_pane);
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
        let Some(tabs) = &self.tabs else { return };
        let focused = tabs.active().focused();
        // An editor with unsaved changes asks for confirmation first.
        if let Some(PaneView::Editor(view)) = self.panes.get(&focused).map(|pane| &pane.view) {
            let view = view.clone();
            if !view.update(cx, |view, cx| view.request_close(cx)) {
                return;
            }
        }
        self.close_pane(focused, window, cx);
    }

    fn new_tab(&mut self, _: &NewTab, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pane) = self.spawn_terminal(window, cx) else {
            return cx.notify();
        };
        if let Some(tabs) = &mut self.tabs {
            tabs.open(pane);
        }
        self.focus_active_pane(window, cx);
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

    /// See [`Self::toggle_file_tree`]; also used by the editor's `SPC f t`.
    fn toggle_file_tree_visibility(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tree_focus = self.file_tree.focus_handle(cx);
        if self.file_tree_visible && tree_focus.is_focused(window) {
            self.file_tree_visible = false;
            self.focus_active_pane(window, cx);
        } else {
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

    /// Applies `change` to the tabs, then re-focuses and redraws.
    fn update_tabs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Tabs),
    ) {
        if let Some(tabs) = &mut self.tabs {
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

    /// The tab bar; only shown when there is more than one tab.
    fn render_tab_bar(&self, tabs: &Tabs, cx: &mut Context<Self>) -> Option<AnyElement> {
        if tabs.len() < 2 {
            return None;
        }
        let mut bar = div()
            .flex()
            .flex_row()
            .flex_shrink_0()
            .h(chrome::TAB_BAR_HEIGHT)
            .bg(chrome::bar_background())
            .text_xs();
        for (index, tab) in tabs.iter().enumerate() {
            let is_active = index == tabs.active_index();
            let title = self.pane_title(tab.focused(), cx);
            let (background, text) = if is_active {
                (chrome::accent(), chrome::text_on_accent())
            } else {
                (chrome::bar_background(), chrome::bar_text())
            };
            bar = bar.child(
                div()
                    .id(("tab", index))
                    .flex()
                    .items_center()
                    .px_3()
                    .max_w(px(220.0))
                    .bg(background)
                    .text_color(text)
                    .border_r_1()
                    .border_color(chrome::divider())
                    .child(div().truncate().child(title))
                    // Clicking a tab shows it.
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.update_tabs(window, cx, |tabs| tabs.select(index));
                    })),
            );
        }
        Some(bar.into_any_element())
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

impl Render for Workspace {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Left to right: optional file tree, then the main column.
        let mut root = div()
            .key_context("Workspace")
            .flex()
            .flex_row()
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
            .on_action(cx.listener(Self::toggle_file_tree));

        if self.file_tree_visible {
            root = root
                .child(
                    div()
                        .flex_shrink_0()
                        .w(px(SIDEBAR_WIDTH))
                        .h_full()
                        .child(self.file_tree.clone()),
                )
                .child(render_divider(Axis::Horizontal));
        }

        // The main column: error line, tab bar, then the active tab.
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
        if let Some(tabs) = &self.tabs {
            if let Some(tab_bar) = self.render_tab_bar(tabs, cx) {
                main = main.child(tab_bar);
            }
            let tab = tabs.active();
            let content = if tab.zoomed {
                // Maximised: only the focused pane, filling the tab.
                self.render_pane(tab.focused(), true, cx)
            } else {
                self.render_node(tab.tree.root(), tab.focused(), cx)
            };
            main = main.child(div().flex_1().min_h_0().child(content));
        }
        root.child(main)
    }
}
