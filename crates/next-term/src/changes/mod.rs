//! The Changes view: review, stage and commit, like git-cola.
//!
//! ```text
//!   next-term ▾  main                       [Fetch] [Pull] [Push 1]  ⋯
//! ┌ Not staged, 2 ───┐  src/main.rs                       [Open in Code]
//! │ M main.rs  src   │ ┌ @@ -10,6 +10,8 @@       Discard  [Stage hunk] ┐
//! │ ? notes.md       │ │ - old line                                    │
//! └──────────────────┘ │ + new line                                    │
//! ┌ Next commit, 1 ──┐ └───────────────────────────────────────────────┘
//! │ A new.rs  crates │ ┌ @@ -40,2 +42,3 @@       Discard  [Stage hunk] ┐
//! │ Commit message…  │ │ ...                                           │
//! │ [ ] Amend        │ └───────────────────────────────────────────────┘
//! │ [ Commit 1 file ]│
//! └──────────────────┘
//! ```
//!
//! What goes in the commit, its message and the button that makes it are one
//! block, as they're one task. `?` shows every key.
//!
//! Keys, in the file lists (git-cola's, plus Vim's and magit's):
//! - `j` / `k` or arrows: select a file (its diff shows on the right);
//! - `s` or Enter: stage the file (unstage, in the staged list);
//!   `S` stages every file, `U` unstages every file;
//! - `d`: discard the file's unstaged changes (delete it, if new); in the
//!   staged list: reset it to the last commit. Always asks first;
//! - Tab or `l`: into the diff (see below); Tab, `h` or Escape come back;
//! - `o` or `e`: open the file in the Code view, at the diff cursor's
//!   change (also the "Open in Code" button, or double-click a diff
//!   line); `c`: write the commit message
//!   (Ctrl/Cmd+Enter commits); `a`: amend; `r` or F5: refresh;
//! - `f` fetch, `F` pull, `P` push; Escape or `q`: leave.
//!
//! In the diff, a cursor line moves with `j` / `k`; `]` / `[` (or `n` /
//! `p`) jump between hunks. `v` starts selecting lines (or Shift+arrows,
//! `J` / `K`, Shift+click, dragging). `s` stages the selected lines, or the
//! cursor's hunk when nothing is selected (unstages, in a staged diff); `d`
//! discards them from the working tree, after asking.
//!
//! Git runs on background threads (`nt_git`), so the view never waits for
//! it; while shown, it refreshes every few seconds to see outside changes
//! (an agent editing files, a commit from a terminal).

mod render;

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, KeyDownEvent,
    ScrollStrategy, Subscription, Task, UniformListScrollHandle, Window,
};
use nt_git::{ChangeKind, FileEntry, LineKind, Repository, Status};

use crate::font::FontSettings;
use crate::scrollbar::{HScroll, SIDEWAYS_STEP};
use crate::text_area::{TextArea, TextAreaEvent};

/// How often the view refreshes itself while shown.
const REFRESH_INTERVAL: Duration = Duration::from_secs(3);

/// What the Changes view asks the workspace to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChangesEvent {
    /// Open this file in the editor, at this line (0-based) if given.
    OpenFile(PathBuf, Option<usize>),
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
    diff: nt_git::FileDiff,
    /// Its longest line, in columns.
    widest: usize,
}

/// A git command that runs in the background (see [`ChangesView::run_git`]).
type GitCommand = Box<dyn FnOnce(&Repository) -> anyhow::Result<String> + Send>;

/// A command that throws work away, waiting for a yes.
struct Question {
    text: String,
    command: GitCommand,
}

/// What to do with diff lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DiffAction {
    /// Stage them (unstage, in a staged diff).
    Toggle,
    /// Throw them away from the working tree.
    Discard,
}

/// Talking to the remote.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Remote {
    Fetch,
    Pull,
    Push,
    /// `push --force-with-lease`, after asking.
    ForcePush,
}

/// The Changes view.
pub struct ChangesView {
    /// Where to look for the repository (the project folder).
    folder: PathBuf,
    /// The repository, if `folder` is in one.
    repo: Option<Repository>,
    branch: String,
    /// Commits ahead of / behind the upstream branch, if it has one.
    ahead_behind: Option<(usize, usize)>,
    status: Status,
    selection: Option<Selection>,
    shown: Option<ShownDiff>,
    /// The diff's cursor row (see `render::row_at` for what rows are).
    cursor: usize,
    /// Where a line selection started, if one is being made: the selected
    /// rows go from here to `cursor`.
    anchor: Option<usize>,
    /// `v` was pressed: moving the cursor selects, without Shift.
    selecting: bool,
    /// The mouse is selecting diff lines (button held since a click).
    dragging: bool,
    /// Width of the file lists column, and height of the commit area, in
    /// pixels (their edges can be dragged; see `render.rs`).
    list_width: f32,
    commit_height: f32,
    /// The Unstaged list's share of the lists' height (the line between
    /// them can be dragged).
    unstaged_share: f32,
    focus: Focus,
    /// The last result or error, for the bottom line: (text, is_error).
    message: Option<(String, bool)>,
    /// A question waiting for an answer before throwing work away.
    question: Option<Question>,
    /// Commit with `--amend`.
    amend: bool,
    commit_box: Entity<TextArea>,
    font: FontSettings,
    /// Whether the view is on screen (it refreshes only then).
    visible: bool,
    focus_handle: FocusHandle,
    diff_scroll: UniformListScrollHandle,
    /// The diff's sideways scroll, for lines wider than the panel, and
    /// how wide the panel is.
    hscroll: HScroll,
    diff_width: Rc<Cell<f32>>,
    /// The refresh in progress, if any.
    refresh_task: Option<Task<()>>,
    /// Repositories to switch to (where you are, the project, other open
    /// terminals and files, recent projects), and whether their menu is
    /// open.
    candidates: Vec<PathBuf>,
    repo_menu: bool,
    /// The `⋯` menu (force push, refresh), and the list of keys (`?`).
    more_menu: bool,
    show_keys: bool,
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
            ahead_behind: None,
            status: Status::default(),
            selection: None,
            shown: None,
            cursor: 0,
            anchor: None,
            selecting: false,
            dragging: false,
            list_width: render::LIST_WIDTH,
            commit_height: render::COMMIT_HEIGHT,
            unstaged_share: 0.5,
            focus: Focus::Files,
            message: None,
            question: None,
            amend: false,
            commit_box,
            font,
            visible: false,
            focus_handle: cx.focus_handle(),
            diff_scroll: UniformListScrollHandle::new(),
            hscroll: HScroll::default(),
            diff_width: Rc::default(),
            refresh_task: None,
            candidates: Vec::new(),
            repo_menu: false,
            more_menu: false,
            show_keys: false,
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
            // Forget the other repository at once (its files must not show
            // under this one's name), and drop a read of it still running:
            // its result would otherwise land after this one is asked for.
            self.repo = None;
            self.status = Status::default();
            self.ahead_behind = None;
            self.branch.clear();
            self.message = None;
            self.refresh_task = None;
            self.refresh(cx);
        }
    }

    /// The repositories the header's menu offers to switch to.
    pub fn set_candidates(&mut self, candidates: Vec<PathBuf>) {
        self.candidates = candidates;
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
        let read_folder = folder.clone();
        let work = cx.background_executor().spawn(async move {
            let repo = Repository::discover(&read_folder)?;
            let status = repo.status();
            let branch = repo.branch();
            let ahead_behind = repo.ahead_behind();
            Some((repo, status, branch, ahead_behind))
        });
        self.refresh_task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.refresh_task = None;
                if this.folder != folder {
                    // Read for a folder shown before: read the new one.
                    this.refresh(cx);
                    return;
                }
                match result {
                    None => {
                        this.repo = None;
                        this.status = Status::default();
                        this.shown = None;
                        this.ahead_behind = None;
                    }
                    Some((repo, status, branch, ahead_behind)) => {
                        this.repo = Some(repo);
                        this.branch = branch;
                        this.ahead_behind = ahead_behind;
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
                        if same_file && this.shown.as_ref().map(|shown| &shown.diff) == Some(&diff)
                        {
                            return; // Nothing changed: keep the cursor and selection.
                        }
                        let rows = render::diff_row_count(&diff);
                        if same_file {
                            // The diff changed (staged lines, an edit): stay
                            // near the same place, without a selection.
                            this.cursor = this.cursor.min(rows.saturating_sub(1));
                        } else {
                            this.cursor = 0;
                            this.diff_scroll.scroll_to_item(0, ScrollStrategy::Top);
                            this.hscroll.set_offset(0.0);
                        }
                        this.anchor = None;
                        this.shown = Some(ShownDiff {
                            selection,
                            untracked: entry.kind == ChangeKind::Untracked,
                            widest: render::widest_line(&diff),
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

    // ----- The diff's cursor and line selection --------------------------------------

    /// The hunk the diff cursor is in.
    fn cursor_hunk(&self) -> Option<usize> {
        let shown = self.shown.as_ref()?;
        render::row_at(&shown.diff, self.cursor).map(|(hunk, _)| hunk)
    }

    /// The selected rows, if a line selection is being made.
    fn selected_rows(&self) -> Option<std::ops::RangeInclusive<usize>> {
        let anchor = self.anchor?;
        Some(anchor.min(self.cursor)..=anchor.max(self.cursor))
    }

    /// The selected added / removed lines, by hunk: (hunk, line indexes),
    /// or `None` when no lines are selected. Context lines and hunk headers
    /// in the selection are left out (they change nothing).
    fn selected_lines(&self) -> Option<Vec<(usize, Vec<usize>)>> {
        let rows = self.selected_rows()?;
        let diff = &self.shown.as_ref()?.diff;
        let mut by_hunk: Vec<(usize, Vec<usize>)> = Vec::new();
        for row in rows {
            let Some((hunk, Some(line))) = render::row_at(diff, row) else {
                continue;
            };
            let kind = diff.hunks[hunk].lines[line].kind;
            if !matches!(kind, LineKind::Added | LineKind::Removed) {
                continue;
            }
            match by_hunk.last_mut() {
                Some((last, lines)) if *last == hunk => lines.push(line),
                _ => by_hunk.push((hunk, vec![line])),
            }
        }
        Some(by_hunk)
    }

    /// Moves the diff cursor to `row` (`extend`: growing the selection).
    fn move_cursor(&mut self, row: usize, extend: bool) {
        let rows = self
            .shown
            .as_ref()
            .map_or(0, |shown| render::diff_row_count(&shown.diff));
        if rows == 0 {
            return;
        }
        if extend {
            self.anchor.get_or_insert(self.cursor);
        } else {
            self.anchor = None;
            self.selecting = false;
        }
        self.cursor = row.min(rows - 1);
        self.diff_scroll
            .scroll_to_item(self.cursor, ScrollStrategy::Top);
    }

    /// Moves the diff cursor to the header of the next (`forward`) or
    /// previous hunk.
    fn jump_hunk(&mut self, forward: bool) {
        let (Some(shown), Some(current)) = (&self.shown, self.cursor_hunk()) else {
            return;
        };
        let on_header = render::hunk_row(&shown.diff, current) == Some(self.cursor);
        let target = if forward {
            current + 1
        } else if on_header {
            current.saturating_sub(1)
        } else {
            current // From inside a hunk, back to its own header first.
        };
        if let Some(row) = render::hunk_row(&shown.diff, target) {
            self.move_cursor(row, false);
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
                    Err(error) => {
                        let text = format!("{error:#}");
                        // The remote has commits we don't (after an amend
                        // or a rebase): offer to force push.
                        if Repository::is_rejected_push(&text) && text.contains("push") {
                            this.show_error("Push rejected: the remote branch has commits yours doesn't".into());
                            this.ask_force_push(Some("Push was rejected."), cx);
                        } else if text.contains("stale info") {
                            this.show_error(
                                "Force push refused: someone pushed to the remote branch since your last fetch. Fetch (f), look at their commits, then decide".into(),
                            );
                        } else {
                            this.show_error(text);
                        }
                    }
                }
                this.refresh(cx);
                cx.notify();
            });
        }));
    }

    fn show_error(&mut self, error: String) {
        self.message = Some((error, true));
    }

    /// Asks `text` before running `command` (which throws work away).
    fn ask(
        &mut self,
        text: String,
        command: impl FnOnce(&Repository) -> anyhow::Result<String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        self.question = Some(Question {
            text,
            command: Box::new(command),
        });
        cx.notify();
    }

    /// Answers the question: runs its command on yes, drops it on no.
    fn answer(&mut self, yes: bool, cx: &mut Context<Self>) {
        if let Some(question) = self.question.take()
            && yes
        {
            self.run_git(cx, question.command);
        }
        cx.notify();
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

    /// Throws away the selected file's changes, after asking: in the
    /// unstaged list its unstaged changes (a new file is deleted); in the
    /// staged list, everything since the last commit.
    fn discard_selected_file(&mut self, cx: &mut Context<Self>) {
        let Some(selection) = self.selection.clone() else {
            return;
        };
        let Some(entry) = self.entry(&selection).cloned() else {
            return;
        };
        let path = entry.path.clone();
        let text = if selection.staged {
            format!(
                "Reset {path} to the last commit? Its staged and unstaged changes will be lost."
            )
        } else if entry.kind == ChangeKind::Untracked {
            format!("Delete the new file {path}? It isn't in git, so it can't be brought back.")
        } else {
            format!("Discard the unstaged changes to {path}? (Its staged changes are kept.)")
        };
        self.ask(
            text,
            move |repo| {
                if selection.staged {
                    repo.reset_to_head(&entry)?;
                } else {
                    repo.discard_unstaged(&entry)?;
                }
                Ok(format!("{path}: changes discarded"))
            },
            cx,
        );
    }

    /// Stages, unstages or discards (see [`DiffAction`]) the selected diff
    /// lines, or, with none selected, the hunk the cursor is in.
    fn act_on_diff(&mut self, action: DiffAction, cx: &mut Context<Self>) {
        let Some(shown) = &self.shown else {
            return;
        };
        let staged = shown.selection.staged;
        if shown.untracked {
            // A new file has no index entry to patch: it goes whole.
            return match action {
                DiffAction::Toggle => self.toggle_selected_file(cx),
                DiffAction::Discard => self.discard_selected_file(cx),
            };
        }
        if action == DiffAction::Discard && staged {
            self.show_error(
                "Staged changes can't be discarded: unstage them first, \
                 or reset the file (d in the staged list)"
                    .into(),
            );
            return cx.notify();
        }
        let diff = shown.diff.clone();
        let (lines, what) = match self.selected_lines() {
            Some(lines) if lines.is_empty() => {
                self.show_error("Select added (+) or removed (-) lines".into());
                return cx.notify();
            }
            Some(lines) => {
                let count: usize = lines.iter().map(|(_, lines)| lines.len()).sum();
                let what = format!("{count} line{}", if count == 1 { "" } else { "s" });
                (Some(lines), what)
            }
            None => (None, "this hunk".to_string()),
        };
        let Some(hunk) = self.cursor_hunk() else {
            return;
        };
        self.anchor = None;
        let command = move |repo: &Repository| -> anyhow::Result<String> {
            match lines {
                None => match (action, staged) {
                    (DiffAction::Discard, _) => repo.discard_hunk(&diff, hunk)?,
                    (DiffAction::Toggle, false) => repo.stage_hunk(&diff, hunk)?,
                    (DiffAction::Toggle, true) => repo.unstage_hunk(&diff, hunk)?,
                },
                // Last hunk first: patching it doesn't move the lines the
                // earlier hunks' patches refer to.
                Some(lines) => {
                    for (hunk, lines) in lines.iter().rev() {
                        match (action, staged) {
                            (DiffAction::Discard, _) => repo.discard_lines(&diff, *hunk, lines)?,
                            (DiffAction::Toggle, false) => repo.stage_lines(&diff, *hunk, lines)?,
                            (DiffAction::Toggle, true) => {
                                repo.unstage_lines(&diff, *hunk, lines)?
                            }
                        }
                    }
                }
            }
            Ok(String::new())
        };
        match action {
            DiffAction::Toggle => self.run_git(cx, command),
            DiffAction::Discard => self.ask(
                format!("Discard {what} from the working tree? This can't be undone."),
                command,
                cx,
            ),
        }
    }

    /// The buttons of the hunk whose header is at `row`: acts on all of it.
    fn act_on_hunk(&mut self, row: usize, action: DiffAction, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        self.focus = Focus::Diff;
        // The cursor on it, with nothing selected.
        self.move_cursor(row, false);
        self.act_on_diff(action, cx);
    }

    /// Fetches, pulls or pushes.
    fn remote(&mut self, remote: Remote, cx: &mut Context<Self>) {
        if self.repo.is_none() || self.git_task.is_some() {
            return;
        }
        if remote == Remote::ForcePush {
            self.ask_force_push(None, cx);
            return;
        }
        let (doing, done) = match remote {
            Remote::Fetch => ("Fetching…", "Fetched"),
            Remote::Pull => ("Pulling…", "Pulled"),
            Remote::Push | Remote::ForcePush => ("Pushing…", "Pushed"),
        };
        self.message = Some((doing.to_string(), false));
        self.run_git(cx, move |repo| {
            let said = match remote {
                Remote::Fetch => repo.fetch()?,
                Remote::Pull => repo.pull()?,
                Remote::Push | Remote::ForcePush => repo.push()?,
            };
            Ok(if said.is_empty() {
                done.to_string()
            } else {
                format!("{done}: {said}")
            })
        });
        cx.notify();
    }

    /// Asks before force-pushing the branch (`--force-with-lease`); `why`
    /// is said first (a rejected push).
    fn ask_force_push(&mut self, why: Option<&str>, cx: &mut Context<Self>) {
        let branch = self.branch.clone();
        let text = format!(
            "{}Force push {branch}? It replaces the remote branch with yours (refused if someone else pushed since your last fetch)",
            why.map(|why| format!("{why} ")).unwrap_or_default()
        );
        self.ask(
            text,
            |repo| {
                let said = repo.force_push()?;
                Ok(if said.is_empty() { "Force-pushed".into() } else { format!("Force-pushed: {said}") })
            },
            cx,
        );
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
        if self.git_task.is_some() {
            return;
        }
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
        let (Some(repo), Some(selection)) = (&self.repo, &self.selection) else {
            return;
        };
        let path = repo.root().join(&selection.path);
        if !path.is_file() {
            self.message = Some((format!("{} is deleted: nothing to open", selection.path), true));
            cx.notify();
            return;
        }
        let line = self.cursor_file_line();
        cx.emit(ChangesEvent::OpenFile(path, line));
    }

    /// The file's line (0-based) at the diff cursor: the line itself, the
    /// next line still in the file for a removed one, the first change for
    /// a hunk's header. `None` without a diff for the selected file.
    fn cursor_file_line(&self) -> Option<usize> {
        let shown = self.shown.as_ref()?;
        if Some(&shown.selection) != self.selection.as_ref() {
            return None;
        }
        let (hunk_index, line) = render::row_at(&shown.diff, self.cursor)?;
        let lines = &shown.diff.hunks[hunk_index].lines;
        let start = match line {
            Some(line) => line,
            // A header: its first added or removed line.
            None => lines
                .iter()
                .position(|line| matches!(line.kind, LineKind::Added | LineKind::Removed))
                .unwrap_or(0),
        };
        let new_line = lines[start..]
            .iter()
            .find_map(|line| line.new_line)
            .or_else(|| lines[..start].iter().rev().find_map(|line| line.new_line))?;
        Some(new_line.saturating_sub(1))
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
        // The list of keys closes with any key.
        if std::mem::take(&mut self.show_keys) {
            cx.stop_propagation();
            return cx.notify();
        }
        if self.more_menu && key == "escape" {
            self.more_menu = false;
            cx.stop_propagation();
            return cx.notify();
        }
        // Escape closes the repository menu first.
        if self.repo_menu && key == "escape" {
            self.repo_menu = false;
            cx.stop_propagation();
            return cx.notify();
        }
        // A question waits for an answer: y or Enter is yes, anything else no.
        if self.question.is_some() {
            self.answer(matches!(key, "y" | "enter"), cx);
            return cx.stop_propagation();
        }
        let has_diff = self
            .shown
            .as_ref()
            .is_some_and(|shown| !shown.diff.is_empty());
        let extend = modifiers.shift || (self.selecting && self.anchor.is_some());
        match (self.focus, key) {
            // Anywhere in the lists and diff.
            (_, "r") | (_, "f5") => self.refresh(cx),
            (_, "?") => self.show_keys = true,
            (_, "R") => self.repo_menu = !self.repo_menu,
            (_, "c") => window.focus(&self.commit_box.focus_handle(cx), cx),
            (_, "o") | (_, "e") => self.open_selected(cx),
            (_, "S") => self.all_files(true, cx),
            (_, "U") => self.all_files(false, cx),
            (_, "a") => self.toggle_amend(cx),
            (_, "f") => self.remote(Remote::Fetch, cx),
            (_, "F") => self.remote(Remote::Pull, cx),
            (_, "P") => self.remote(Remote::Push, cx),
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
            (Focus::Files, "d") => self.discard_selected_file(cx),
            (Focus::Files, "tab") | (Focus::Files, "l") | (Focus::Files, "right") if has_diff => {
                self.focus = Focus::Diff;
                self.move_cursor(self.cursor, false);
            }

            // The diff: a cursor line, and a selection of lines.
            (Focus::Diff, "j") | (Focus::Diff, "down") => self.move_cursor(self.cursor + 1, extend),
            (Focus::Diff, "k") | (Focus::Diff, "up") => {
                self.move_cursor(self.cursor.saturating_sub(1), extend)
            }
            (Focus::Diff, "J") => self.move_cursor(self.cursor + 1, true),
            (Focus::Diff, "K") => self.move_cursor(self.cursor.saturating_sub(1), true),
            (Focus::Diff, "]") | (Focus::Diff, "n") => self.jump_hunk(true),
            (Focus::Diff, "[") | (Focus::Diff, "p") => self.jump_hunk(false),
            (Focus::Diff, "v") => {
                self.anchor = match self.anchor {
                    Some(_) => None,
                    None => Some(self.cursor),
                };
                self.selecting = self.anchor.is_some();
            }
            (Focus::Diff, "s") | (Focus::Diff, "enter") => self.act_on_diff(DiffAction::Toggle, cx),
            (Focus::Diff, "d") => self.act_on_diff(DiffAction::Discard, cx),
            (Focus::Diff, "escape") if self.anchor.is_some() => self.anchor = None,
            // Sideways; at the left edge, back to the lists.
            (Focus::Diff, "l") | (Focus::Diff, "right") => self.hscroll.scroll_by(SIDEWAYS_STEP),
            (Focus::Diff, "h") | (Focus::Diff, "left") if self.hscroll.offset() > 0.0 => {
                self.hscroll.scroll_by(-SIDEWAYS_STEP);
            }
            (Focus::Diff, "tab")
            | (Focus::Diff, "h")
            | (Focus::Diff, "left")
            | (Focus::Diff, "escape") => {
                self.focus = Focus::Files;
                self.anchor = None;
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }
}
