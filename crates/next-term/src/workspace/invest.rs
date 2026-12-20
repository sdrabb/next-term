//! Showing the Investments view (optional; see `invest_view.rs`).
//!
//! It exists only while turned on (`SPC t I`, the "Open" menu, or
//! `[investments] enabled = true` in the settings, where the switch is
//! saved): otherwise there's no view, no bar pill and no network request.

use gpui::{AppContext as _, Context, Entity, Focusable as _, Window};

use super::Workspace;
use crate::actions::{ShowInvestments, ToggleInvestmentsTab};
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
        let invest = match self.invest.clone() {
            Some(invest) => invest,
            // Off: turn it on (and remember it).
            None => {
                self.set_investments_enabled(true, window, cx);
                let Some(invest) = self.invest.clone() else { return };
                invest
            }
        };
        if self.in_full_view() {
            self.hide_changes(window, cx);
        }
        self.showing_invest = true;
        window.focus(&invest.focus_handle(cx), cx);
        window.set_window_title("Investments");
        cx.notify();
    }

    /// `SPC t I`, the "Open" menu, or the Invest pill's right-click menu:
    /// turns the Investments tab on or off, and saves it in the settings.
    pub(super) fn toggle_investments_tab(
        &mut self,
        _: &ToggleInvestmentsTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let on = self.invest.is_none();
        self.set_investments_enabled(on, window, cx);
        if on {
            self.toggle_investments(&ShowInvestments, window, cx);
        }
    }

    /// Creates or drops the Investments view (dropping it stops its price
    /// requests), and saves the choice in the settings file.
    pub(super) fn set_investments_enabled(&mut self, enabled: bool, window: &mut Window, cx: &mut Context<Self>) {
        if enabled && self.invest.is_none() {
            let invest = cx.new(|cx| InvestView::new(&self.config.investments, cx));
            self._invest_subscription = Some(cx.subscribe_in(&invest, window, Self::on_invest_event));
            self.invest = Some(invest);
        } else if !enabled && self.invest.is_some() {
            if self.showing_invest {
                self.hide_changes(window, cx);
            }
            self.invest = None;
            self._invest_subscription = None;
        }
        self.config.investments.enabled = enabled;
        if let Err(error) = nt_config::Config::save_investments_enabled(enabled) {
            self.error = Some(format!("Couldn't save the Investments setting: {error:#}"));
        }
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
