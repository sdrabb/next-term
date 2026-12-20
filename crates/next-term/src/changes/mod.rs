//! The Changes view: review, stage and commit, like git-cola.
//!
//! ```text
//! ┌ Unstaged ────────┬ Diff of the selected file ────────────────┐
//! │ M src/main.rs    │ @@ -10,6 +10,8 @@          [Stage hunk]   │
//! │ ? notes.md       │ - old line                                 │
//! ├ Staged ──────────┤ + new line                                 │
//! │ A crates/new.rs  │                                            │
//! ├──────────────────┴────────────────────────────────────────────┤
//! │ Commit message…                      [ ] Amend   [Commit]      │
//! └───────────────────────────────────────────────────────────────┘
//! ```
//!
//! Keys, in the file lists (git-cola's, plus Vim's):
//! - `j` / `k` or arrows: select a file (its diff shows on the right);
//! - `s` or Enter: stage the file (unstage, in the staged list);
//!   `S` stages every file, `U` unstages every file;
//! - Tab or `l`: into the diff, where `j` / `k` pick a hunk and `s` or
//!   Enter stages (unstages) it; Tab, `h` or Escape go back;
//! - `o`: open the file in the editor; `c`: write the commit message
//!   (Ctrl/Cmd+Enter commits); `r` or F5: refresh; Escape or `q`: leave.
//!
//! The mouse works too: click a file, double-click to stage / unstage it,
//! the buttons on hunks and section headers, the Amend box and Commit.
//!
//! Git runs on background threads (`nt_git`), so the view never waits for
//! it; while shown, it refreshes every few seconds to see outside changes
//! (an agent editing files, a commit from a terminal).

mod render;

use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, KeyDownEvent,
    ScrollStrategy, Subscription, Task, UniformListScrollHandle, Window,
};
use nt_git::{FileDiff, FileEntry, Repository, Status};

use crate::font::FontSettings;
use crate::text_area::{TextArea, TextAreaEvent};

/// How often the view refreshes itself while shown.
const REFRESH_INTERVAL: Duration = Duration::from_secs(3);

/// What the Changes view asks the workspace to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChangesEvent {
    /// Open this file in the editor.
    OpenFile(PathBuf),
    /// Leave the view.
    Close,
}

/// Which part of the view the keys go to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Focus {
    Files,
    Diff,
}

/// The selected file: in which list, and its path (kept across refreshes).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Selection {
    staged: bool,
    path: String,
}

/// The diff on the right, and which file / side it's for.
struct ShownDiff {
    selection: Selection,
    /// Untracked files can only be staged whole.
    untracked: bool,
    diff: FileDiff,
}

/// The Changes view.
pub struct ChangesView {
    /// Where to look for the repository (the project folder).
    folder: PathBuf,
    /// The repository, if `folder` is in one.
    repo: Option<Repository>,
    branch: String,
    status: Status,
    selection: Option<Selection>,
    shown: Option<ShownDiff>,
    /// The hunk picked in the diff (for keys).
    hunk: usize,
    focus: Focus,
    /// The last result or error, for the bottom line: (text, is_error).
    message: Option<(String, bool)>,
    /// Commit with `--amend`.
    amend: bool,
    commit_box: Entity<TextArea>,
    font: FontSettings,
    /// Whether the view is on screen (it refreshes only then).
    visible: bool,
    focus_handle: FocusHandle,
    diff_scroll: UniformListScrollHandle,
    /// The refresh in progress, if any.
    refresh_task: Option<Task<()>>,
    /// A git command in progress, if any.
    git_task: Option<Task<()>>,
    _poll: Task<()>,
    _commit_box_subscription: Subscription,
}

impl EventEmitter<ChangesEvent> for ChangesView {}

impl Focusable for ChangesView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl ChangesView {
    /// A Changes view for the repository containing `folder`.
    pub fn new(
        folder: &Path,
        font: FontSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let commit_box = cx.new(|cx| TextArea::new("Commit message (Ctrl+Enter to commit)", cx));
        let subscription =
            cx.subscribe_in(
                &commit_box,
                window,
                |this, _, event, window, cx| match event {
                    TextAreaEvent::Submit => this.commit(cx),
                    TextAreaEvent::Cancel => window.focus(&this.focus_handle, cx),
                },
            );
        Self {
            folder: folder.to_path_buf(),
            repo: None,
            branch: String::new(),
            status: Status::default(),
            selection: None,
            shown: None,
            hunk: 0,
            focus: Focus::Files,
            message: None,
            amend: false,
            commit_box,
            font,
            visible: false,
            focus_handle: cx.focus_handle(),
            diff_scroll: UniformListScrollHandle::new(),
            refresh_task: None,
            git_task: None,
            _poll: Self::poll(cx),
            _commit_box_subscription: subscription,
        }
    }

    /// Looks for the repository in another folder (the project changed).
    pub fn set_folder(&mut self, folder: &Path, cx: &mut Context<Self>) {
        if self.folder != folder {
            self.folder = folder.to_path_buf();
            self.selection = None;
            self.shown = None;
            self.refresh(cx);
        }
    }

    /// Shows or hides the view; showing it refreshes it.
    pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        self.visible = visible;
        if visible {
            self.refresh(cx);
        }
    }

    /// Refreshes every [`REFRESH_INTERVAL`] while visible.
    fn poll(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(REFRESH_INTERVAL).await;
                let alive = this.update(cx, |this, cx| {
                    if this.visible && this.git_task.is_none() {
                        this.refresh(cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
    }

    // ----- Reading the repository ---------------------------------------------------

    /// Re-reads the status (and the shown diff) on a background thread.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.refresh_task.is_some() {
            return;
        }
        let folder = self.folder.clone();
        let work = cx.background_executor().spawn(async move {
            let repo = Repository::discover(&folder)?;
            let status = repo.status();
            let branch = repo.branch();
            Some((repo, status, branch))
        });
        self.refresh_task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.refresh_task = None;
                match result {
                    None => {
                        this.repo = None;
                        this.status = Status::default();
                        this.shown = None;
                    }
                    Some((repo, status, branch)) => {
                        this.repo = Some(repo);
                        this.branch = branch;
                        match status {
                            Ok(status) => this.apply_status(status, cx),
                            Err(error) => this.show_error(format!("{error:#}")),
                        }
                    }
                }
                cx.notify();
            });
        }));
    }

    /// Takes a new status: keeps the selection on the same file if it's
    /// still listed, else on the file now at the same place, then reloads
    /// the diff.
    fn apply_status(&mut self, status: Status, cx: &mut Context<Self>) {
        let old_row = self.selected_row();
        self.status = status;
        let still_listed = self
            .selection
            .as_ref()
            .is_some_and(|selection| self.row_of(selection).is_some());
        if !still_listed {
            let rows = self.row_count();
            self.selection = (rows > 0)
                .then(|| self.selection_at(old_row.unwrap_or(0).min(rows - 1)))
                .flatten();
        }
        self.load_diff(cx);
    }

    /// Loads the diff of the selected file (on a background thread).
    fn load_diff(&mut self, cx: &mut Context<Self>) {
        let (Some(repo), Some(selection)) = (self.repo.clone(), self.selection.clone()) else {
            self.shown = None;
            return;
        };
        let Some(entry) = self.entry(&selection).cloned() else {
            self.shown = None;
            return;
        };
        let staged = selection.staged;
        let work = cx
            .background_executor()
            .spawn(async move { repo.diff(&entry, staged).map(|diff| (entry, diff)) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                // The selection may have moved on meanwhile.
                if this.selection.as_ref() != Some(&selection) {
                    return;
                }
                match result {
                    Ok((entry, diff)) => {
                        let same_file = this
                            .shown
                            .as_ref()
                            .is_some_and(|shown| shown.selection == selection);
                        if !same_file {
                            this.hunk = 0;
                            this.diff_scroll.scroll_to_item(0, ScrollStrategy::Top);
                        }
                        this.hunk = this.hunk.min(diff.hunks.len().saturating_sub(1));
                        this.shown = Some(ShownDiff {
                            selection,
                            untracked: entry.kind == nt_git::ChangeKind::Untracked,
                            diff,
                        });
                    }
                    Err(error) => this.show_error(format!("{error:#}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ----- The two lists as one list of rows -----------------------------------------

    /// Unstaged files first, then staged ones.
    fn row_count(&self) -> usize {
        self.status.unstaged.len() + self.status.staged.len()
    }

    /// The selection for row `row`.
    fn selection_at(&self, row: usize) -> Option<Selection> {
        let unstaged = self.status.unstaged.len();
        let (staged, entry) = if row < unstaged {
            (false, self.status.unstaged.get(row)?)
        } else {
            (true, self.status.staged.get(row - unstaged)?)
        };
        Some(Selection {
            staged,
            path: entry.path.clone(),
        })
    }

    /// The row of `selection`, if listed.
    fn row_of(&self, selection: &Selection) -> Option<usize> {
        let find = |entries: &[FileEntry]| entries.iter().position(|e| e.path == selection.path);
        if selection.staged {
            find(&self.status.staged).map(|index| index + self.status.unstaged.len())
        } else {
            find(&self.status.unstaged)
        }
    }

    fn selected_row(&self) -> Option<usize> {
        self.selection
            .as_ref()
            .and_then(|selection| self.row_of(selection))
    }

    /// The listed entry for `selection`.
    fn entry(&self, selection: &Selection) -> Option<&FileEntry> {
        let entries = if selection.staged {
            &self.status.staged
        } else {
            &self.status.unstaged
        };
        entries.iter().find(|entry| entry.path == selection.path)
    }

    /// Selects row `row` and shows its diff.
    fn select_row(&mut self, row: usize, cx: &mut Context<Self>) {
        if let Some(selection) = self.selection_at(row) {
            self.selection = Some(selection);
            self.focus = Focus::Files;
            self.load_diff(cx);
            cx.notify();
        }
    }

    // ----- Git commands ----------------------------------------------------------------

    /// Runs `command` on a background thread, then refreshes. Its `Ok`
    /// text (if not empty) or its error goes to the bottom line.
    fn run_git(
        &mut self,
        cx: &mut Context<Self>,
        command: impl FnOnce(&Repository) -> anyhow::Result<String> + Send + 'static,
    ) {
        let Some(repo) = self.repo.clone() else {
            return;
        };
        if self.git_task.is_some() {
            return; // One command at a time.
        }
        let work = cx
            .background_executor()
            .spawn(async move { command(&repo) });
        self.git_task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.git_task = None;
                match result {
                    Ok(text) if text.is_empty() => this.message = None,
                    Ok(text) => this.message = Some((text, false)),
                    Err(error) => this.show_error(format!("{error:#}")),
                }
                this.refresh(cx);
                cx.notify();
            });
        }));
    }

    fn show_error(&mut self, error: String) {
        self.message = Some((error, true));
    }

    /// Stages the selected file, or unstages it if it's in the staged list.
    fn toggle_selected_file(&mut self, cx: &mut Context<Self>) {
        let Some(selection) = self.selection.clone() else {
            return;
        };
        self.run_git(cx, move |repo| {
            if selection.staged {
                repo.unstage_file(&selection.path)?;
            } else {
                repo.stage_file(&selection.path)?;
            }
            Ok(String::new())
        });
    }

    /// Stages (`stage`) or unstages every listed file.
    fn all_files(&mut self, stage: bool, cx: &mut Context<Self>) {
        let entries = if stage {
            &self.status.unstaged
        } else {
            &self.status.staged
        };
        let paths: Vec<String> = entries.iter().map(|entry| entry.path.clone()).collect();
        self.run_git(cx, move |repo| {
            for path in &paths {
                if stage {
                    repo.stage_file(path)?;
                } else {
                    repo.unstage_file(path)?;
                }
            }
            Ok(String::new())
        });
    }

    /// Stages (or, in a staged diff, unstages) hunk `index` of the diff.
    fn toggle_hunk(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(shown) = &self.shown else {
            return;
        };
        if shown.untracked {
            // A new file has no index entry to patch: stage it whole.
            return self.toggle_selected_file(cx);
        }
        let diff = shown.diff.clone();
        let staged = shown.selection.staged;
        self.hunk = index;
        self.run_git(cx, move |repo| {
            if staged {
                repo.unstage_hunk(&diff, index)?;
            } else {
                repo.stage_hunk(&diff, index)?;
            }
            Ok(String::new())
        });
    }

    /// Commits the staged changes with the commit box's message.
    fn commit(&mut self, cx: &mut Context<Self>) {
        let message = self.commit_box.read(cx).text().to_string();
        let amend = self.amend;
        if !amend && self.status.staged.is_empty() {
            self.show_error("Nothing staged to commit: stage files or hunks first".into());
            cx.notify();
            return;
        }
        let commit_box = self.commit_box.clone();
        let Some(repo) = self.repo.clone() else {
            return;
        };
        let work = cx
            .background_executor()
            .spawn(async move { repo.commit(&message, amend) });
        self.git_task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.git_task = None;
                match result {
                    Ok(summary) => {
                        this.message = Some((format!("Committed: {summary}"), false));
                        this.amend = false;
                        commit_box.update(cx, |text, cx| text.set_text("", cx));
                        this.focus = Focus::Files;
                    }
                    Err(error) => this.show_error(format!("Commit failed: {error:#}")),
                }
                this.refresh(cx);
                cx.notify();
            });
        }));
    }

    /// Turns amending on or off. Turning it on with an empty message box
    /// fills it with the last commit's message, to edit.
    fn toggle_amend(&mut self, cx: &mut Context<Self>) {
        self.amend = !self.amend;
        let empty = self.commit_box.read(cx).text().trim().is_empty();
        if self.amend
            && empty
            && let Some(message) = self.repo.as_ref().and_then(Repository::last_commit_message)
        {
            self.commit_box
                .update(cx, |text, cx| text.set_text(message, cx));
        }
        cx.notify();
    }

    /// Asks the workspace to open the selected file in the editor.
    fn open_selected(&mut self, cx: &mut Context<Self>) {
        if let (Some(repo), Some(selection)) = (&self.repo, &self.selection) {
            cx.emit(ChangesEvent::OpenFile(repo.root().join(&selection.path)));
        }
    }

    // ----- Keys ---------------------------------------------------------------------

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        if modifiers.control || modifiers.platform || modifiers.alt {
            return; // Shortcuts are for the app.
        }
        // Named keys ("enter", "tab", "down") by name; others by the char
        // they type (so Shift+S is "S").
        let key = if keystroke.key.chars().count() > 1 {
            keystroke.key.as_str()
        } else {
            keystroke
                .key_char
                .as_deref()
                .unwrap_or(keystroke.key.as_str())
        };
        let hunks = self
            .shown
            .as_ref()
            .map_or(0, |shown| shown.diff.hunks.len());
        match (self.focus, key) {
            // Anywhere in the lists and diff.
            (_, "r") | (_, "f5") => self.refresh(cx),
            (_, "c") => window.focus(&self.commit_box.focus_handle(cx), cx),
            (_, "o") => self.open_selected(cx),
            (_, "S") => self.all_files(true, cx),
            (_, "U") => self.all_files(false, cx),
            (_, "a") => self.toggle_amend(cx),
            (Focus::Files, "escape") | (_, "q") => cx.emit(ChangesEvent::Close),

            // The file lists.
            (Focus::Files, "j") | (Focus::Files, "down") => {
                let next = self.selected_row().map_or(0, |row| row + 1);
                if next < self.row_count() {
                    self.select_row(next, cx);
                }
            }
            (Focus::Files, "k") | (Focus::Files, "up") => {
                let previous = self.selected_row().map_or(0, |row| row.saturating_sub(1));
                self.select_row(previous, cx);
            }
            (Focus::Files, "s") | (Focus::Files, "enter") => self.toggle_selected_file(cx),
            (Focus::Files, "tab") | (Focus::Files, "l") | (Focus::Files, "right") if hunks > 0 => {
                self.focus = Focus::Diff;
                self.scroll_to_hunk(self.hunk);
            }

            // The diff's hunks.
            (Focus::Diff, "j") | (Focus::Diff, "down") => {
                self.hunk = (self.hunk + 1).min(hunks.saturating_sub(1));
                self.scroll_to_hunk(self.hunk);
            }
            (Focus::Diff, "k") | (Focus::Diff, "up") => {
                self.hunk = self.hunk.saturating_sub(1);
                self.scroll_to_hunk(self.hunk);
            }
            (Focus::Diff, "s") | (Focus::Diff, "enter") => self.toggle_hunk(self.hunk, cx),
            (Focus::Diff, "tab")
            | (Focus::Diff, "h")
            | (Focus::Diff, "left")
            | (Focus::Diff, "escape") => self.focus = Focus::Files,
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Scrolls the diff so hunk `index` is at the top.
    fn scroll_to_hunk(&self, index: usize) {
        if let Some(row) = self
            .shown
            .as_ref()
            .and_then(|shown| render::hunk_row(&shown.diff, index))
        {
            self.diff_scroll.scroll_to_item(row, ScrollStrategy::Top);
        }
    }
}
