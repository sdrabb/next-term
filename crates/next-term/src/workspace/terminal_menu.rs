//! The right-click menu of terminal panes.
//!
//! Every entry runs the same action as its keyboard shortcut (shown next
//! to it), on the terminal that was right-clicked.

use gpui::{
    AnyElement, AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement as _, Pixels, Point, Styled as _, Window, anchored,
    div, px,
};
use nt_workspace::PaneId;

use super::Workspace;
use crate::actions::{
    BroadcastAll, BroadcastOff, ClearScrollback, ClosePane, Copy, DecreaseFontSize,
    IncreaseFontSize, NewTab, Paste, ResetFontSize, ResetTerminal, SelectTheme, ShowInCode,
    SplitHorizontally, SplitVertically, ToggleMaximize,
};
use crate::context_menu::{ContextMenu, ContextMenuEvent, MenuEntry};

impl Workspace {
    /// The entries of a terminal's menu.
    fn terminal_menu_entries(&self) -> Vec<MenuEntry> {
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

    /// Shows the menu for terminal pane `pane` at `position`.
    pub(super) fn show_terminal_menu(
        &mut self,
        pane: PaneId,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let entries = self.terminal_menu_entries();
        let menu = cx.new(|cx| ContextMenu::new(entries, cx));
        let subscription = cx.subscribe_in(&menu, window, move |this, _, event, window, cx| {
            this.context_menu = None;
            // Back to the terminal first, so the action reaches it (and the
            // workspace above it), as if its shortcut had been pressed.
            this.on_pane_clicked(pane, cx);
            this.focus_active_pane(window, cx);
            if let ContextMenuEvent::Chosen(action) = event {
                window.dispatch_action(action.boxed_clone(), cx);
            }
            cx.notify();
        });
        window.focus(&menu.focus_handle(cx), cx);
        self.context_menu = Some((menu, position, pane, subscription));
        cx.notify();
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
            if let Some((_, _, pane, _)) = this.context_menu.take() {
                this.on_pane_clicked(pane, cx);
            }
            this.focus_active_pane(window, cx);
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
