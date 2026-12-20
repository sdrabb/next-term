//! Showing the Changes view (review, stage, commit; see `changes/`).
//!
//! It's a third view next to Terminals and Code, but not made of panes:
//! while it's shown it fills the window below the bar, and leaving it
//! returns to the Terminals or Code view as it was.

use gpui::{Context, Entity, Focusable as _, Window};

use super::Workspace;
use crate::actions::ShowChanges;
use crate::changes::{ChangesEvent, ChangesView};

impl Workspace {
    /// F9 / `SPC g s` / the bar: shows the Changes view, or leaves it.
    pub(super) fn toggle_changes(
        &mut self,
        _: &ShowChanges,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.showing_changes {
            self.hide_changes(window, cx);
        } else {
            self.show_changes(window, cx);
        }
    }

    /// Shows the Changes view (refreshed) and gives it the keys.
    pub(super) fn show_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.showing_changes = true;
        let root = self.project_root.clone();
        self.changes.update(cx, |changes, cx| {
            changes.set_folder(&root, cx);
            changes.set_visible(true, cx);
        });
        window.focus(&self.changes.focus_handle(cx), cx);
        window.set_window_title("Changes");
        cx.notify();
    }

    /// Leaves the Changes view, back to the Terminals or Code view.
    pub(super) fn hide_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.showing_changes {
            return;
        }
        self.showing_changes = false;
        self.changes
            .update(cx, |changes, cx| changes.set_visible(false, cx));
        self.focus_active_pane(window, cx);
    }

    /// Requests from the Changes view.
    pub(super) fn on_changes_event(
        &mut self,
        _: &Entity<ChangesView>,
        event: &ChangesEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            ChangesEvent::OpenFile(path) => {
                self.hide_changes(window, cx);
                self.open_file(path.clone(), window, cx);
            }
            ChangesEvent::Close => self.hide_changes(window, cx),
        }
    }
}
