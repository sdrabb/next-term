//! Switching colour themes.
//!
//! The active theme lives in `nt_theme` (one global choice). Views read it
//! while drawing, so switching only has to tell terminals (they keep their
//! own copy of the colours) and redraw. The choice is saved in the session.

use gpui::{AppContext as _, Context, Window};

use super::{PaneView, Workspace};
use crate::actions::{NextTheme, SelectTheme};
use crate::picker::Picker;

impl Workspace {
    /// At startup: the theme from the settings file, unless the session
    /// remembers one picked in the app (see `restore_session`).
    pub(super) fn apply_configured_theme(&mut self) {
        if let Some(name) = &self.config.theme
            && !nt_theme::set_current(name)
        {
            self.error = Some(format!(
                "Unknown theme \"{name}\" in the settings; SPC T s lists them"
            ));
        }
    }

    /// Makes `name` the active theme everywhere.
    pub(super) fn apply_theme(&mut self, name: &str, cx: &mut Context<Self>) {
        if !nt_theme::set_current(name) {
            return;
        }
        for pane in self.panes.values() {
            if let PaneView::Terminal(view) = &pane.view {
                view.update(cx, |view, cx| view.apply_theme(cx));
            }
        }
        // Editors and the file tree read the theme when drawing.
        cx.notify();
        for pane in self.panes.values() {
            if let PaneView::Editor(view) = &pane.view {
                view.update(cx, |_, cx| cx.notify());
            }
        }
        self.file_tree.update(cx, |_, cx| cx.notify());
    }

    /// The theme picker moved onto `name`: show it, remembering the theme
    /// to return to if the picker is closed without choosing.
    pub(super) fn preview_theme(&mut self, name: &'static str, cx: &mut Context<Self>) {
        if self.theme_before_preview.is_none() {
            self.theme_before_preview = Some(nt_theme::current().name);
        }
        self.apply_theme(name, cx);
    }

    /// The picker closed without choosing: undo any preview.
    pub(super) fn end_theme_preview(&mut self, cx: &mut Context<Self>) {
        if let Some(name) = self.theme_before_preview.take() {
            self.apply_theme(name, cx);
        }
    }

    /// `SPC T s`: choose a theme from a list, previewing as you move.
    pub(super) fn select_theme(
        &mut self,
        _: &SelectTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let picker = cx.new(Picker::themes);
        self.show_picker_entity(picker, window, cx);
    }

    /// `SPC T n`: the next theme in the list.
    pub(super) fn next_theme(&mut self, _: &NextTheme, _: &mut Window, cx: &mut Context<Self>) {
        let next = nt_theme::next();
        self.apply_theme(next.name, cx);
        self.error = None;
        log::info!("theme: {}", next.label);
    }
}
