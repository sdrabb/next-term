//! The workspace: the root view of a window.
//!
//! It owns every pane in the window and shows them according to the layout
//! kept in `nt_workspace::Tabs` (tabs, each a tree of splits). It handles the
//! layout shortcuts (split, close, move focus, resize, maximise, tabs,
//! broadcast) by updating that layout and re-rendering.
//!
//! Who does what:
//! - `nt_workspace` decides *where* panes go (pure logic, unit-tested);
//! - this file maps pane ids to views and draws the result;
//! - each `TerminalView` handles its own typing, mouse and drawing.
//!
//! Like Terminator, each pane has a small title bar: highlighted when the
//! pane is focused and red while broadcasting.

use std::collections::HashMap;

use gpui::{
    AnyElement, Context, Entity, Focusable as _, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, Subscription, Window,
    div, px,
};
use nt_config::Config;
use nt_workspace::{Axis, Direction, Node, PaneId, Tabs};

use crate::actions::{
    BroadcastAll, BroadcastOff, ClosePane, FocusDown, FocusLeft, FocusNextPane, FocusPreviousPane,
    FocusRight, FocusUp, NewTab, NextTab, PreviousTab, ResizeDown, ResizeLeft, ResizeRight,
    ResizeUp, SplitHorizontally, SplitVertically, ToggleFullScreen, ToggleMaximize,
};
use crate::chrome;
use crate::terminal_view::{TerminalView, TerminalViewEvent};

/// Title used when the program in a pane hasn't set one.
const DEFAULT_TITLE: &str = "next-term";

/// A pane's view, plus our subscription to its events. GPUI cancels a
/// subscription when its handle is dropped, so it lives as long as the pane.
struct Pane {
    view: Entity<TerminalView>,
    _subscription: Subscription,
}

/// The root view of a window.
pub struct Workspace {
    /// Settings used to start new terminals.
    config: Config,
    /// Tabs and their split layouts. `None` only if the very first terminal
    /// failed to start (we then show the error instead of crashing).
    tabs: Option<Tabs>,
    /// The view for each pane in `tabs`.
    panes: HashMap<PaneId, Pane>,
    /// Source of new pane ids.
    next_pane_id: u64,
    /// When true, typing in any terminal goes to all of them.
    broadcasting: bool,
    /// The most recent error to show, e.g. a terminal that failed to start.
    error: Option<String>,
}

impl Workspace {
    /// Builds the workspace with one tab holding one terminal.
    pub fn new(config: &Config, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut workspace = Self {
            config: config.clone(),
            tabs: None,
            panes: HashMap::new(),
            next_pane_id: 1,
            broadcasting: false,
            error: None,
        };
        if let Some(first) = workspace.spawn_pane(window, cx) {
            workspace.tabs = Some(Tabs::new(first));
            workspace.focus_active_pane(window, cx);
        }
        workspace
    }

    /// Starts a new terminal and registers its view. Returns `None` (and
    /// records the error for display) if the terminal couldn't start.
    fn spawn_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<PaneId> {
        let view = match TerminalView::spawn(&self.config, cx) {
            Ok(view) => view,
            Err(error) => {
                log::error!("could not start a terminal: {error:#}");
                self.error = Some(format!("Could not start a terminal: {error:#}"));
                return None;
            }
        };
        let id = PaneId(self.next_pane_id);
        self.next_pane_id += 1;

        let broadcasting = self.broadcasting;
        view.update(cx, |view, _| view.set_broadcasting(broadcasting));

        let subscription = cx.subscribe_in(&view, window, move |this, _, event, window, cx| {
            this.on_pane_event(id, event, window, cx)
        });
        self.panes.insert(
            id,
            Pane {
                view,
                _subscription: subscription,
            },
        );
        Some(id)
    }

    /// Reacts to something that happened in pane `id`.
    fn on_pane_event(
        &mut self,
        id: PaneId,
        event: &TerminalViewEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            TerminalViewEvent::TitleChanged => cx.notify(),
            TerminalViewEvent::Focused => {
                if let Some(tabs) = &mut self.tabs {
                    tabs.active_mut().focus(id);
                }
                cx.notify();
            }
            TerminalViewEvent::BroadcastInput(bytes) => {
                for view in self.other_views(id) {
                    view.read(cx).write_input(bytes.clone());
                }
            }
            TerminalViewEvent::BroadcastPaste(text) => {
                for view in self.other_views(id) {
                    view.read(cx).paste_text(text);
                }
            }
            TerminalViewEvent::Exited => self.close_pane(id, window, cx),
        }
    }

    /// The views of every pane except `id`.
    fn other_views(&self, id: PaneId) -> Vec<Entity<TerminalView>> {
        self.panes
            .iter()
            .filter(|(pane_id, _)| **pane_id != id)
            .map(|(_, pane)| pane.view.clone())
            .collect()
    }

    /// Gives keyboard focus to the active tab's focused pane, and updates the
    /// window title to match it.
    fn focus_active_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tabs) = &self.tabs else { return };
        let Some(pane) = self.panes.get(&tabs.active().focused()) else {
            return;
        };
        window.focus(&pane.view.focus_handle(cx), cx);
        let title = pane
            .view
            .read(cx)
            .title()
            .unwrap_or(DEFAULT_TITLE)
            .to_string();
        window.set_window_title(&title);
        cx.notify();
    }

    /// Removes pane `id`. When the last pane goes, the app quits (Terminator
    /// closes its window the same way).
    fn close_pane(&mut self, id: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tabs) = &mut self.tabs else { return };
        let window_still_has_panes = tabs.remove_pane(id);
        // Dropping the view ends the terminal session.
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
        let Some(new_pane) = self.spawn_pane(window, cx) else {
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
        if let Some(tabs) = &self.tabs {
            let focused = tabs.active().focused();
            self.close_pane(focused, window, cx);
        }
    }

    fn new_tab(&mut self, _: &NewTab, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pane) = self.spawn_pane(window, cx) else {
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

    /// Turns broadcasting on or off in every pane.
    fn set_broadcasting(&mut self, broadcasting: bool, cx: &mut Context<Self>) {
        self.broadcasting = broadcasting;
        for pane in self.panes.values() {
            pane.view
                .update(cx, |view, _| view.set_broadcasting(broadcasting));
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
    fn pane_title(&self, id: PaneId, cx: &Context<Self>) -> String {
        self.panes
            .get(&id)
            .and_then(|pane| pane.view.read(cx).title().map(str::to_string))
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
    fn render_node(&self, node: &Node, focused: PaneId, cx: &Context<Self>) -> AnyElement {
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
                container = container.child(self.render_divider(split.axis));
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

    /// The line between two split children.
    fn render_divider(&self, axis: Axis) -> AnyElement {
        let line = div().flex_shrink_0().bg(chrome::divider());
        match axis {
            Axis::Horizontal => line.w(chrome::DIVIDER_THICKNESS).h_full(),
            Axis::Vertical => line.h(chrome::DIVIDER_THICKNESS).w_full(),
        }
        .into_any_element()
    }

    /// One pane: a Terminator-style title bar above the terminal.
    fn render_pane(&self, id: PaneId, is_focused: bool, cx: &Context<Self>) -> AnyElement {
        let Some(pane) = self.panes.get(&id) else {
            return div().into_any_element();
        };
        let (background, text) = if self.broadcasting {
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
            .child(div().truncate().child(self.pane_title(id, cx)));

        div()
            .flex()
            .flex_col()
            .size_full()
            .child(title_bar)
            .child(div().flex_1().min_h_0().child(pane.view.clone()))
            .into_any_element()
    }
}

impl Render for Workspace {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut root = div()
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
            .on_action(cx.listener(Self::toggle_full_screen));

        if let Some(error) = &self.error {
            root = root.child(
                div()
                    .flex_shrink_0()
                    .p_2()
                    .text_xs()
                    .text_color(chrome::error_text())
                    .child(error.clone()),
            );
        }

        let Some(tabs) = &self.tabs else {
            return root;
        };
        if let Some(tab_bar) = self.render_tab_bar(tabs, cx) {
            root = root.child(tab_bar);
        }

        let tab = tabs.active();
        let content = if tab.zoomed {
            // Maximised: only the focused pane, filling the tab.
            self.render_pane(tab.focused(), true, cx)
        } else {
            self.render_node(tab.tree.root(), tab.focused(), cx)
        };
        root.child(div().flex_1().min_h_0().child(content))
    }
}
