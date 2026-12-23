//! The status bar at the bottom of the window. Left: what matters now, one
//! thing at a time (broadcasting, a terminal waiting for you, else the keys
//! of the view). Right: the network and the system.

use gpui::prelude::FluentBuilder as _;
use gpui::{AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _, StatefulInteractiveElement as _, Styled as _, div, px};

use super::{PaneView, Workspace};
use crate::actions::NextWaiting;
use crate::chrome;

impl Workspace {
    pub(super) fn render_status_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .h(chrome::STATUS_BAR_HEIGHT)
            .text_xs()
            .text_color(chrome::hint_text())
            .child(self.render_status(cx))
            .child(div().flex_1())
            .child(self.route.clone())
            .child(self.system_monitor.clone())
            .into_any_element()
    }

    fn render_status(&self, cx: &mut Context<Self>) -> AnyElement {
        let row = || div().flex().items_center().gap_4().min_w_0().pl(px(6.0));
        if self.broadcasting {
            let count = self.panes.values().filter(|pane| matches!(pane.view, PaneView::Terminal(_))).count();
            let terminals = if count == 1 { "1 terminal".to_string() } else { format!("{count} terminals") };
            return row()
                .child(div().text_color(chrome::broadcast()).child(format!("Typing goes to {terminals}")))
                .child(chrome::key_hint("Stop", "Alt+O"))
                .into_any_element();
        }
        // The leader key that works here (Space alone is text in terminals).
        let leader = self.leader_key.as_ref().map_or("SPC".to_string(), |key| key.label().to_string());
        if let Some(first) = self.waiting.iter().find(|waiting| waiting.agent).or(self.waiting.first()) {
            let name = &first.name;
            let text = match (self.waiting.len(), first.agent) {
                (1, true) => format!("{name} is waiting"),
                (1, false) => format!("{name} rang the bell"),
                (count, _) => format!("{count} terminals are waiting"),
            };
            return row()
                .child(
                    div()
                        .id("status-waiting")
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .min_w_0()
                        .cursor_pointer()
                        .text_color(chrome::attention())
                        .child(chrome::attention_dot())
                        .child(div().truncate().child(text))
                        .on_click(cx.listener(|this, _, window, cx| this.next_waiting(&NextWaiting, window, cx))),
                )
                .child(chrome::key_hint("Go to it", format!("{leader} a n")))
                .into_any_element();
        }
        if self.showing_changes {
            return row()
                .child(chrome::key_hint("Stage", "s"))
                .child(chrome::key_hint("Select lines", "v"))
                .child(chrome::key_hint("All keys", "?"))
                .into_any_element();
        }
        if self.showing_notes {
            let list = self.notes.read(cx).cursor_in_list(cx);
            return if list { row()
                .child(chrome::key_hint("Tick", "Ctrl+Enter"))
                .child(chrome::key_hint("Next one", "Enter"))
                .child(chrome::key_hint("Move", "Alt+Up / Down"))
            } else { row()
                .child(chrome::key_hint("Find or write", "Ctrl+P"))
                .child(chrome::key_hint("New note", "Ctrl+N"))
                .child(chrome::key_hint("Recent or folders", "Ctrl+E"))
            }
            .into_any_element();
        }
        let editor = self.views.focused_pane().and_then(|id| self.editor(id));
        if editor.is_some_and(|editor| editor.read(cx).shows_change()) && !self.agent_panel.focused && !self.in_full_view() {
            return row().child(chrome::key_hint("Close the change", "Esc")).into_any_element();
        }
        if self.showing_history && self.history.read(cx).is_reviewing() {
            return row()
                .child(chrome::key_hint("Reviewed, next file", "Space"))
                .child(chrome::key_hint("Next / previous change", "]  ["))
                .child(chrome::key_hint("Comment", "c"))
                .child(chrome::key_hint("Commits", "s"))
                .child(chrome::key_hint("Ask the agent", "Ctrl+Shift+L"))
                .into_any_element();
        }
        if self.showing_history {
            return row()
                .child(chrome::key_hint("Ask the agent", "Ctrl+Shift+L"))
                .child(chrome::key_hint("Review a PR", "p"))
                .when(self.agent_panel_visible(), |row| row.child(chrome::key_hint("History or agent", "Ctrl+Shift+J")))
                .into_any_element();
        }
        if self.agent_panel_visible() {
            return row()
                .child(chrome::key_hint("Ask about the selected lines", "Ctrl+Shift+L"))
                .child(chrome::key_hint("Code or agent", "Ctrl+Shift+J"))
                .into_any_element();
        }
        row().child(chrome::key_hint("All commands", format!("{leader} Space"))).into_any_element()
    }
}
