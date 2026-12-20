//! A right-click menu: a list of commands shown at the mouse.
//!
//! Each entry runs an action (the same actions as the keyboard shortcuts),
//! so the menu adds no behaviour of its own. The owner builds the entries,
//! shows the menu, and on [`ContextMenuEvent::Chosen`] focuses the pane the
//! menu was opened for and dispatches the action there.
//!
//! Keys: Up/Down to move, Enter to choose, Escape to close. A click
//! outside closes it too (the owner draws a backdrop for that).

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Action, App, Context, EventEmitter, FocusHandle, Focusable, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, Render, StatefulInteractiveElement as _,
    Styled as _, Window, div, px,
};

use crate::chrome;

/// One line of the menu.
pub enum MenuEntry {
    /// A command: its label, the shortcut shown next to it, and its action.
    Item {
        label: String,
        shortcut: String,
        action: Box<dyn Action>,
    },
    /// A thin line between groups of commands.
    Separator,
}

impl MenuEntry {
    /// A command entry.
    pub fn item(
        label: impl Into<String>,
        shortcut: impl Into<String>,
        action: impl Action,
    ) -> Self {
        MenuEntry::Item {
            label: label.into(),
            shortcut: shortcut.into(),
            action: Box::new(action),
        }
    }
}

/// What the menu tells its owner.
pub enum ContextMenuEvent {
    /// Run this action (the menu is done).
    Chosen(Box<dyn Action>),
    /// Closed without choosing.
    Dismissed,
}

/// The menu view.
pub struct ContextMenu {
    entries: Vec<MenuEntry>,
    /// Index into `entries` of the highlighted command.
    selected: usize,
    focus_handle: FocusHandle,
}

impl EventEmitter<ContextMenuEvent> for ContextMenu {}

impl Focusable for ContextMenu {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl ContextMenu {
    pub fn new(entries: Vec<MenuEntry>, cx: &mut Context<Self>) -> Self {
        let mut menu = Self {
            entries,
            selected: 0,
            focus_handle: cx.focus_handle(),
        };
        menu.selected = menu.step_from(usize::MAX, 1);
        menu
    }

    /// The next command (not separator) after `from` in direction `step`,
    /// wrapping around. `usize::MAX` with step 1 means "the first one".
    fn step_from(&self, from: usize, step: isize) -> usize {
        let count = self.entries.len() as isize;
        if count == 0 {
            return 0;
        }
        let mut index = if from == usize::MAX {
            -1
        } else {
            from as isize
        };
        for _ in 0..count {
            index = (index + step).rem_euclid(count);
            if matches!(self.entries[index as usize], MenuEntry::Item { .. }) {
                return index as usize;
            }
        }
        0
    }

    fn choose(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(MenuEntry::Item { action, .. }) = self.entries.get(index) {
            cx.emit(ContextMenuEvent::Chosen(action.boxed_clone()));
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => cx.emit(ContextMenuEvent::Dismissed),
            "enter" => self.choose(self.selected, cx),
            "down" => self.selected = self.step_from(self.selected, 1),
            "up" => self.selected = self.step_from(self.selected, -1),
            _ => {}
        }
        cx.stop_propagation();
        cx.notify();
    }
}

impl Render for ContextMenu {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut menu = div()
            .key_context("ContextMenu")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .flex()
            .flex_col()
            .min_w(px(260.0))
            .py_1()
            .bg(chrome::bar_background())
            .border_1()
            .border_color(chrome::divider())
            .rounded_md()
            .shadow_lg()
            .text_sm();

        for (index, entry) in self.entries.iter().enumerate() {
            menu = match entry {
                MenuEntry::Separator => menu.child(div().my_1().h(px(1.0)).bg(chrome::divider())),
                MenuEntry::Item {
                    label, shortcut, ..
                } => {
                    let is_selected = index == self.selected;
                    menu.child(
                        div()
                            .id(("menu-item", index))
                            .flex()
                            .items_center()
                            .gap_4()
                            .px_3()
                            .h(px(24.0))
                            .text_color(chrome::bar_text())
                            .when(is_selected, |item| {
                                item.bg(chrome::accent())
                                    .text_color(chrome::text_on_accent())
                            })
                            .child(div().flex_1().child(label.clone()))
                            .child(div().text_xs().opacity(0.7).child(shortcut.clone()))
                            .on_mouse_move(cx.listener(move |this, _, _, cx| {
                                if this.selected != index {
                                    this.selected = index;
                                    cx.notify();
                                }
                            }))
                            .on_click(cx.listener(move |this, _, _, cx| this.choose(index, cx))),
                    )
                }
            };
        }
        menu
    }
}
