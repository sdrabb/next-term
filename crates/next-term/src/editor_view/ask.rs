//! Asking an AI agent about some lines without leaving them: Ctrl+Shift+L
//! opens a box right under the selection, to type the question in. Enter
//! asks (the workspace gives the lines and the question to the agent, see
//! `workspace/agent.rs`), Escape closes the box.

use gpui::{
    AnyElement, AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Subscription, Window, anchored, deferred, div,
    point, px,
};

use super::{EditorView, EditorViewEvent};
use crate::chrome;
use crate::font::CellMetrics;
use crate::text_area::{TextArea, TextAreaEvent};
use crate::workspace::Excerpt;

/// How high the box is, with a short question. (A long one makes it higher;
/// it then moves up as needed, to stay in the window.)
const HEIGHT: f32 = 142.0;

/// The open box.
pub(super) struct Ask {
    /// The lines asked about, as they were when it was opened.
    excerpt: Excerpt,
    /// Who is asked.
    agent: String,
    input: Entity<TextArea>,
    /// The question is on its way to the agent.
    asking: bool,
    _subscription: Subscription,
}

impl EditorView {
    /// Opens the box for the selected lines (or the cursor's), to ask
    /// `agent`. Returns false if there are no lines.
    pub fn open_ask(&mut self, agent: String, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(excerpt) = self.excerpt() else { return false };
        // Opened again: the question typed so far stays.
        let input = match self.ask.take() {
            Some(ask) => ask.input,
            None => cx.new(|cx| TextArea::for_question("What do you want to know, or change?", cx)),
        };
        let subscription = cx.subscribe_in(&input, window, |this, input, event, window, cx| match event {
            TextAreaEvent::Submit => {
                let question = input.read(cx).text().trim().to_string();
                if let Some(ask) = this.ask.as_ref().filter(|ask| !ask.asking) {
                    cx.emit(EditorViewEvent::Ask { excerpt: ask.excerpt.clone(), question });
                }
            }
            TextAreaEvent::Cancel => this.close_ask(window, cx),
        });
        window.focus(&input.focus_handle(cx), cx);
        self.close_change(cx);
        // Makes room for the box under the lines.
        let handle = self.scroll.0.borrow().base_handle.clone();
        let mut offset = handle.offset();
        let bottom = offset.y + self.row_height * excerpt.last as f32 + px(HEIGHT + 8.0);
        let hidden = bottom - handle.bounds().size.height;
        if hidden > px(0.0) {
            offset.y = (offset.y - hidden).max(-handle.max_offset().y);
            handle.set_offset(offset);
        }
        self.ask = Some(Ask { excerpt, agent, input, asking: false, _subscription: subscription });
        cx.notify();
        true
    }

    /// While the question is on its way, the box takes no other.
    pub fn set_asking(&mut self, asking: bool, cx: &mut Context<Self>) {
        if let Some(ask) = &mut self.ask {
            ask.asking = asking;
            cx.notify();
        }
    }

    /// Closes the box; the text gets the keys again, if the box had them.
    pub fn close_ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ask) = self.ask.take() {
            if ask.input.focus_handle(cx).is_focused(window) {
                window.focus(&self.focus_handle, cx);
            }
            cx.notify();
        }
    }

    pub(super) fn render_ask(&self, window: &mut Window, _: &mut Context<Self>) -> Option<AnyElement> {
        let ask = self.ask.as_ref()?;
        let metrics = CellMetrics::measure(&self.font, window);
        let gutter = self.gutter_width(metrics);
        let list = self.scroll.0.borrow().base_handle.clone();
        let rows = self.rows();
        // Under the last line (at the file's end, above the first), but
        // always in the pane: scrolled away, it waits at the edge.
        let below = f32::from(list.offset().y + self.row_height * (rows.row_of(ask.excerpt.last - 1) + 1) as f32) + 4.0;
        let room = (f32::from(list.bounds().size.height) - HEIGHT - 4.0).max(0.0);
        let above = f32::from(list.offset().y + self.row_height * rows.row_of(ask.excerpt.first - 1) as f32) - HEIGHT - 4.0;
        let top = if below > room && above >= 0.0 { above.min(room) } else { below.clamp(0.0, room) };
        let origin = self.origin.get();
        let position = point(origin.x + gutter, origin.y + px(top));
        let width = (list.bounds().size.width - gutter - px(24.0)).clamp(px(350.0), px(640.0));

        let card = ask_card(&ask.agent, &ask.excerpt.lines(), &ask.input, ask.asking)
            .w(width)
            .shadow_lg()
            .occlude()
            // Clicks in the box aren't clicks in the text.
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation());
        Some(
            deferred(anchored().position(position).snap_to_window_with_margin(px(4.0)).child(card))
                .with_priority(1)
                .into_any_element(),
        )
    }
}

/// The box to ask `agent` about something (`about`: in a few words). The
/// History view has one too.
pub fn ask_card(agent: &str, about: &str, input: &Entity<TextArea>, asking: bool) -> gpui::Stateful<gpui::Div> {
    let submit = {
        let input = input.clone();
        move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut gpui::App| input.update(cx, |_, cx| cx.emit(TextAreaEvent::Submit))
    };
    div()
        .id("ask-agent")
        .flex()
        .flex_col()
        .gap_2()
        .p_3()
        .bg(chrome::bar_background())
        .text_color(chrome::bar_text())
        .text_xs()
        .border_1()
        .border_color(chrome::divider())
        .rounded(chrome::PANE_RADIUS)
        .child(format!("Ask {agent} about {about}"))
        .child(div().text_sm().child(input.clone()))
        .child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .text_color(chrome::hint_text())
                .child(chrome::key_hint("New line", "Shift+Enter"))
                .child(chrome::key_hint("Close", "Esc"))
                .child(div().flex_1())
                .child(chrome::primary_button("ask-submit", if asking { "Asking…" } else { "Ask" }).h(px(24.0)).px_3().on_click(submit)),
        )
}
