//! Showing the Changes view (review, stage, commit; see `changes/`).
//!
//! It's a third view next to Terminals and Code, but not made of panes:
//! while it's shown it fills the window below the bar, and leaving it
//! returns to the Terminals or Code view as it was.

use gpui::{App, Context, Entity, Focusable as _, Window};
use nt_editor::Position;

use super::{PaneView, Workspace};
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

    /// Shows the Changes view (refreshed) and gives it the keys. It shows
    /// the repository of where you are: from the Terminals view, the
    /// focused terminal's folder; from the Code view, the focused file's
    /// folder. If that isn't in a git repository (a terminal in your home
    /// folder, say), the file tree's project. Its header names the
    /// repository and switches to the others open.
    pub(super) fn show_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_history(cx);
        self.leave_todo(cx);
        self.leave_notes(cx);
        self.leave_investments();
        self.showing_changes = true;
        let candidates = self.repository_candidates(cx);
        let root = self.working_repository(cx);
        self.changes.update(cx, |changes, cx| {
            changes.set_candidates(candidates);
            changes.set_folder(&root, cx);
            changes.set_visible(true, cx);
        });
        window.focus(&self.changes.focus_handle(cx), cx);
        window.set_window_title("Changes");
        cx.notify();
    }

    /// The folder you're working in, in the view shown: the focused
    /// terminal's, or the focused file's; the project folder otherwise.
    pub(super) fn current_folder(&self, cx: &App) -> std::path::PathBuf {
        let focused = self.views.active_tabs().map(|tabs| tabs.active().focused());
        let folder = focused
            .and_then(|id| self.panes.get(&id))
            .and_then(|pane| match &pane.view {
                PaneView::Terminal(view) => view.read(cx).working_directory(),
                PaneView::Editor(view) => view.read(cx).path().parent().map(Into::into),
            });
        folder
            .filter(|folder| folder.is_dir())
            .unwrap_or_else(|| self.project_root.clone())
    }

    /// The repository you're working in: the one of where you are (see
    /// [`Self::current_folder`]), or, if that isn't in one, the file
    /// tree's project's. Without any, where you are.
    pub(super) fn working_repository(&self, cx: &App) -> std::path::PathBuf {
        let here = nt_project::project_root_of(&self.current_folder(cx));
        if is_repository(&here) {
            return here;
        }
        let project = nt_project::project_root_of(&self.project_root);
        if is_repository(&project) { project } else { here }
    }

    /// The git repositories you have open, for the Changes view's menu:
    /// where you are first, then the file tree's project, the other
    /// terminals' and files' repositories, and recent projects.
    fn repository_candidates(&self, cx: &App) -> Vec<std::path::PathBuf> {
        let mut folders = vec![self.current_folder(cx), self.project_root.clone()];
        for pane in self.panes.values() {
            folders.extend(match &pane.view {
                PaneView::Terminal(view) => view.read(cx).working_directory(),
                PaneView::Editor(view) => view.read(cx).path().parent().map(Into::into),
            });
        }
        folders.extend(self.recent.projects.iter().take(10).cloned());
        let mut repositories: Vec<std::path::PathBuf> = Vec::new();
        for folder in folders {
            let root = nt_project::project_root_of(&folder);
            if is_repository(&root) && !repositories.contains(&root) {
                repositories.push(root);
            }
        }
        repositories
    }

    /// Leaves the Changes (or History) view, back to the Terminals or
    /// Code view.
    pub(super) fn hide_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.in_full_view() {
            return;
        }
        self.leave_history(cx);
        self.leave_todo(cx);
        self.leave_notes(cx);
        self.leave_investments();
        if self.showing_changes {
            self.showing_changes = false;
            self.changes
                .update(cx, |changes, cx| changes.set_visible(false, cx));
        }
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
            ChangesEvent::OpenFile(path, line) => {
                self.hide_changes(window, cx);
                let editor = self.open_file(path.clone(), window, cx);
                if let (Some(editor), Some(line)) = (editor, *line) {
                    editor.update(cx, |editor, cx| editor.go_to(Position::new(line, 0), cx));
                }
            }
            ChangesEvent::Close => self.hide_changes(window, cx),
        }
    }
}

/// Whether `folder` is the top of a git repository (or worktree).
fn is_repository(folder: &std::path::Path) -> bool {
    folder.join(".git").exists()
}
