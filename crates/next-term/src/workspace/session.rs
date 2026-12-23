//! Restoring the window as it was: views, tabs, splits, terminals (in
//! their folders, with their AI agents resumed) and open files.
//!
//! The session is saved every few seconds while the app runs and once more
//! when it quits, to a file per project folder (see `nt_session`). At the
//! next start in the same folder, [`Workspace::restore_session`] rebuilds
//! it.
//!
//! Agents: if a terminal was running a known agent CLI (settings:
//! `[[agents]]`; claude, copilot and pi by default), the restored terminal
//! types that agent's resume command, e.g. `claude --continue`, which
//! picks up its most recent conversation in that folder. Other programs
//! are not restarted: only the folder is restored.

use std::time::Duration;

use gpui::{Context, Window};
use nt_config::AgentConfig;
use nt_editor::Position;
use nt_session::{FORMAT_VERSION, PaneState, Session, ViewState};
use nt_workspace::{PaneId, ViewKind};

use super::{PaneView, Workspace};

/// How often the session is saved while running.
const AUTOSAVE_INTERVAL: Duration = Duration::from_secs(5);

impl Workspace {
    /// Rebuilds the saved session for this project, if there is one.
    /// Returns false if there was nothing to restore.
    pub(super) fn restore_session(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.session_path = nt_session::session_path(&self.project_root);
        let Some(session) = self.session_path.as_deref().and_then(nt_session::load) else {
            return false;
        };

        if let Some(theme) = &session.theme {
            nt_theme::set_current(theme);
        }
        if let Some(keymap) = session.keymap.as_deref().and_then(nt_editor::Keymap::parse) {
            self.keymap = keymap;
        }
        if let Some(root) = session.tree_root.as_deref().filter(|root| root.is_dir()) {
            self.file_tree
                .update(cx, |tree, cx| tree.set_root(root, cx));
            self.project_root = root.to_path_buf();
        }
        self.file_tree_visible = session.file_tree_visible;
        self.view_bar_order = session.view_bar_order.clone();
        if let Some(width) = session.file_tree_width {
            self.sidebar_width = width;
        }
        if let Some(width) = session.notes_tree_width {
            self.notes.update(cx, |notes, _| notes.set_sidebar_width(width));
        }

        if let Some(panel) = &session.agent_panel {
            self.agent_panel.restore(panel);
        }

        for (kind, saved) in [
            (ViewKind::Terminals, &session.terminals),
            (ViewKind::Code, &session.code),
        ] {
            let tabs = saved.as_ref().and_then(|saved| {
                nt_session::restore_tabs(saved, |pane| self.restore_pane(pane, window, cx))
            });
            self.views.set_tabs(kind, tabs);
        }
        self.views.show(match session.active_view {
            ViewState::Terminals => ViewKind::Terminals,
            ViewState::Code => ViewKind::Code,
        });
        // E.g. every saved terminal's folder is gone: show what's left.
        if self.views.active_tabs().is_none() {
            self.views.show(self.views.active_kind().other());
        }
        self.last_saved_session = Some(session);
        !self.views.is_empty()
    }

    /// Recreates one saved pane; `None` if it can't be (e.g. the file was
    /// deleted, or the terminal failed to start).
    fn restore_pane(
        &mut self,
        pane: &PaneState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<PaneId> {
        match pane {
            PaneState::Terminal { cwd, resume, title } => {
                let id = self.spawn_terminal(cwd.as_deref(), resume.clone(), window, cx)?;
                if let Some(PaneView::Terminal(view)) = self.panes.get(&id).map(|pane| &pane.view) {
                    view.update(cx, |view, cx| view.set_custom_title(title.as_deref(), cx));
                }
                Some(id)
            }
            PaneState::Editor { path, line, column } => {
                if !path.is_file() {
                    return None;
                }
                let id = self.spawn_editor(path.clone(), window, cx);
                if let Some(editor) = self.editor(id) {
                    let position = Position::new(*line, *column);
                    editor.update(cx, |editor, cx| editor.go_to(position, cx));
                }
                Some(id)
            }
        }
    }

    /// The current state, ready to save.
    fn capture_session(&self, cx: &mut Context<Self>) -> Session {
        // Save the theme only if it was picked in the app, so the settings
        // file stays in charge otherwise.
        let configured = self
            .config
            .theme
            .as_deref()
            .unwrap_or(nt_theme::THEMES[0].name);
        let theme = nt_theme::current().name;
        // The same for the keymap.
        let configured_keymap =
            nt_editor::Keymap::parse(&self.config.editor.keymap).unwrap_or(nt_editor::Keymap::VsCode);

        let capture = |kind| {
            let tabs = self.views.tabs(kind)?;
            nt_session::capture_tabs(tabs, |id| self.pane_state(id, cx))
        };
        Session {
            version: FORMAT_VERSION,
            theme: (theme != configured).then(|| theme.to_string()),
            keymap: (self.keymap != configured_keymap).then(|| self.keymap.name().to_string()),
            active_view: match self.views.active_kind() {
                ViewKind::Terminals => ViewState::Terminals,
                ViewKind::Code => ViewState::Code,
            },
            file_tree_visible: self.file_tree_visible,
            view_bar_order: self.view_bar_order.clone(),
            file_tree_width: (self.sidebar_width != super::SIDEBAR_WIDTH)
                .then_some(self.sidebar_width),
            notes_tree_width: self.notes.read(cx).custom_sidebar_width(),
            tree_root: self.file_tree.read(cx).root().map(Into::into),
            agent_panel: self.agent_panel.save(),
            terminals: capture(ViewKind::Terminals),
            code: capture(ViewKind::Code),
        }
    }

    /// What to save for pane `id`.
    fn pane_state(&self, id: PaneId, cx: &Context<Self>) -> Option<PaneState> {
        match &self.panes.get(&id)?.view {
            PaneView::Terminal(view) => {
                let view = view.read(cx);
                let resume = view
                    .foreground_command()
                    .and_then(|command| AgentConfig::find(&self.config.agents, &command))
                    .map(|agent| agent.resume.clone());
                Some(PaneState::Terminal {
                    cwd: view.working_directory(),
                    resume,
                    title: view.custom_title().map(Into::into),
                })
            }
            PaneView::Editor(view) => {
                let view = view.read(cx);
                let cursor = view.cursor();
                Some(PaneState::Editor {
                    path: view.path().to_path_buf(),
                    line: cursor.line,
                    column: cursor.column,
                })
            }
        }
    }

    /// Writes the session if it changed since the last write.
    pub(super) fn save_session(&mut self, cx: &mut Context<Self>) {
        self.history.update(cx, |history, _| history.save_review_place());
        let Some(path) = self.session_path.clone() else {
            return;
        };
        let session = self.capture_session(cx);
        if self.last_saved_session.as_ref() == Some(&session) {
            return;
        }
        match nt_session::save(&path, &session) {
            Ok(()) => self.last_saved_session = Some(session),
            Err(error) => log::warn!("could not save the session: {error:#}"),
        }
    }

    /// Saves the session every few seconds, and when the app quits.
    pub(super) fn start_autosave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.session_path.is_none() {
            self.session_path = nt_session::session_path(&self.project_root);
        }
        self._quit_hook = Some(cx.on_app_quit(|this, cx| {
            this.notes.update(cx, |notes, cx| notes.finish_page(cx));
            this.save_session(cx);
            async {}
        }));
        // Closing the window (its close button) ends the app too; save
        // first, while the terminals can still be asked what they run.
        let this = cx.entity().downgrade();
        window.on_window_should_close(cx, move |_, cx| {
            if let Some(this) = this.upgrade() {
                this.update(cx, |this, cx| {
                    this.notes.update(cx, |notes, cx| notes.finish_page(cx));
                    this.save_session(cx);
                });
            }
            true
        });
        self._autosave = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(AUTOSAVE_INTERVAL).await;
                if this.update(cx, |this, cx| this.save_session(cx)).is_err() {
                    break; // The workspace is gone.
                }
            }
        }));
    }
}
