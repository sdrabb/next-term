//! Showing the Investments view (optional; see `invest_view.rs`).
//!
//! It exists only with `[investments] enabled = true` in the settings:
//! otherwise there's no view, no bar pill and no network request.

use gpui::{Context, Entity, Focusable as _, Window};

use super::Workspace;
use crate::actions::ShowInvestments;
use crate::invest_view::{InvestEvent, InvestView};

impl Workspace {
    /// Alt+5 / `SPC t i` / the bar: shows the Investments view, or leaves it.
    pub(super) fn toggle_investments(
        &mut self,
        _: &ShowInvestments,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.showing_invest {
            return self.hide_changes(window, cx);
        }
        let Some(invest) = self.invest.clone() else {
            self.error = Some(
                "Investments are off: add [investments] enabled = true to ~/.config/next-term/config.toml and restart"
                    .into(),
            );
            return cx.notify();
        };
        if self.in_full_view() {
            self.hide_changes(window, cx);
        }
        self.showing_invest = true;
        window.focus(&invest.focus_handle(cx), cx);
        window.set_window_title("Investments");
        cx.notify();
    }

    /// Marks the Investments view hidden (without moving the focus).
    pub(super) fn leave_investments(&mut self) {
        self.showing_invest = false;
    }

    /// Requests from the Investments view.
    pub(super) fn on_invest_event(
        &mut self,
        _: &Entity<InvestView>,
        event: &InvestEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InvestEvent::OpenFile(path) => {
                self.hide_changes(window, cx);
                self.open_file(path.clone(), window, cx);
            }
            InvestEvent::Close => self.hide_changes(window, cx),
        }
    }
}
