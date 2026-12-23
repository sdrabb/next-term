//! Showing the History view (commits, like gitk; see `history/`).
//!
//! Like the Changes view, it fills the window below the bar while shown,
//! and leaving it returns to the Terminals or Code view as it was.

use gpui::{Context, Entity, Focusable as _, Window};

use super::{PaneView, Workspace};
use crate::actions::{FileHistory, ShowHistory};
use crate::editor_view::LineOrigin;
use crate::history::{HistoryEvent, HistoryView};

impl Workspace {
    /// F10 / `SPC g l` / the bar: shows the History view of the repository
    /// you're in, or leaves it.
    pub(super) fn toggle_history(
        &mut self,
        _: &ShowHistory,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.showing_history {
            self.hide_changes(window, cx);
        } else {
            self.show_history(None, window, cx);
        }
    }

    /// `SPC g f`: the history of the focused file.
    pub(super) fn file_history(
        &mut self,
        _: &FileHistory,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let file = self
            .views
            .focused_pane()
            .and_then(|id| self.panes.get(&id))
            .and_then(|pane| match &pane.view {
                PaneView::Editor(view) => Some(view.read(cx).path().to_path_buf()),
                PaneView::Terminal(_) => None,
            });
        match file {
            Some(file) => self.show_history(Some(file), window, cx),
            None => {
                self.error = Some("File history: focus a file first".into());
                cx.notify();
            }
        }
    }

    /// Shows the History view (only `file`'s history, if given).
    pub(super) fn show_history(
        &mut self,
        file: Option<std::path::PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let root = match file.as_ref().and_then(|file| file.parent()) {
            Some(folder) => nt_project::project_root_of(folder),
            None => self.working_repository(cx),
        };
        self.enter_history(window, cx, |history, cx| history.show(&root, file.as_deref(), cx));
    }

    /// The commit that wrote a line, in the History view, at that line.
    pub(super) fn show_line_change(&mut self, origin: &LineOrigin, window: &mut Window, cx: &mut Context<Self>) {
        self.enter_history(window, cx, |history, cx| history.show_line_change(origin, cx));
    }

    fn enter_history(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        show: impl FnOnce(&mut HistoryView, &mut Context<HistoryView>),
    ) {
        if self.showing_changes {
            self.showing_changes = false;
            self.changes
                .update(cx, |changes, cx| changes.set_visible(false, cx));
        }
        self.leave_investments();
        self.leave_notes(cx);
        self.showing_history = true;
        self.history.update(cx, show);
        window.focus(&self.history.focus_handle(cx), cx);
        window.set_window_title("History");
        cx.notify();
    }

    /// Marks the History view hidden (without moving the focus).
    pub(super) fn leave_history(&mut self, cx: &mut Context<Self>) {
        if self.showing_history {
            self.showing_history = false;
            self.history.update(cx, |history, _| history.hide());
        }
    }

    /// Requests from the History view.
    pub(super) fn on_history_event(
        &mut self,
        _: &Entity<HistoryView>,
        event: &HistoryEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            HistoryEvent::OpenFile(path) => {
                self.hide_changes(window, cx);
                self.open_file(path.clone(), window, cx);
            }
            HistoryEvent::Ask { about, root, question } => {
                self.ask_from_history(about.clone(), root.clone(), question.clone(), window, cx);
            }
            HistoryEvent::WantsAgent { review, question } => {
                self.ask_about_history(*review, question.clone(), window, cx);
            }
            HistoryEvent::Close => self.hide_changes(window, cx),
        }
    }
}
