//! The History view: browse commits, like gitk.
//!
//! ```text
//! ┌ History · next-term   [● All branches]  file: main.rs × [Fetch all] [Refresh] ┐
//! │ ●   d213c0d  (main) (origin/main)  File tabs, Analyze…   Ann       2h   │
//! │ │ ● 91ab2c3  (feature/x)  WIP lanes                       Ann       1d   │
//! │ ●─╯ adf5dfb  (v0.1.1)  Device tree highlighting           Ann       3d   │
//! ├───────────────────────────────────────────────┬─────────────────────────┤
//! │ commit d213c0d…  Author, date, parents         │ M README.md             │
//! │ message                                        │ A crates/…/analyze.rs   │
//! │ diff of the selected file                      │                         │
//! └───────────────────────────────────────────────┴─────────────────────────┘
//! ```
//!
//! - **All branches** (`a`, or the button) shows every branch, tag, remote
//!   branch and stash, like `gitk --all`; off, only what `HEAD` reaches.
//! - The graph is drawn from lanes computed by `nt_git::graph`.
//! - Keys: `j` / `k` move, `g` / `G` first / last, Tab goes commits →
//!   files → diff; `/` finds text in messages, authors, ids and branch
//!   names (`n` / `N` next / previous); `S` finds commits that add or
//!   remove some text (`git log -S`); `y` copies the commit id; `o` opens
//!   the file; `r` refreshes; `U` fetches every remote; `q` or Escape
//!   leaves.
//! - With a file set (`SPC g f` in an editor) only its history is shown.
//! - From a line in an editor (`SPC g w`, a click on its blame) the commit
//!   that wrote it is shown, at that line, in the file's history.
//! - `f` filters the commits by author, message, date, changed text, ...
//!   (see `filter.rs`); the graph is a plain list while filtering.
//! - The details and diff are text that can be selected with the mouse and
//!   copied (Ctrl+Shift+C, Ctrl+C, `y`); see `text.rs`.
//! - Right-click a commit for git commands (check out, branch, tag,
//!   cherry-pick, revert, merge, rebase, reset); see `menu.rs`.
//! - The line between the commits and the details, and the one left of
//!   the files, can be dragged.
//!
//! - A pull request (`p`) is laid out for reading it: its files at the left,
//!   the diff at full height, the commits in a list that opens over the
//!   files; see `review.rs`, and `comments.rs` for the comments in the diff.
//!
//! Git runs on background threads, so the view never waits for it.

mod comments;
mod filter;
mod menu;
mod render;
mod recents;
mod review;
mod text;

use std::cell::Cell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    App, ClipboardItem, Context, EventEmitter, FocusHandle, Focusable, KeyDownEvent, Pixels,
    Point, ScrollHandle, ScrollStrategy, Task, UniformListScrollHandle, Window, point, px,
};
use nt_git::{Commit, CommitDetails, GraphRow, LineKind, LogFilter, LogOptions, Repository};

use crate::editor_view::LineOrigin;
use crate::font::{CellMetrics, FontSettings};
use crate::line_input::{LineInput, LineKey};
use crate::scrollbar::{HScroll, SIDEWAYS_STEP};
use review::{Ask, Review};
use menu::{Menu, Prompt, Question};
use text::{TextPosition, TextRow};

/// How many commits are read at first; scrolling to the end reads more.
const PAGE: usize = 2000;
/// To find a commit wherever it is (git wants a number).
const EVERYTHING: usize = i32::MAX as usize;
/// Moving through commits quickly loads only where it stops.
const DETAILS_DELAY: Duration = Duration::from_millis(60);

/// What the History view asks the workspace to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HistoryEvent {
    /// Open this file in the editor.
    OpenFile(PathBuf),
    /// A question typed here is for the agent: what it's about, in which
    /// repository.
    Ask { about: String, root: PathBuf, question: String },
    /// Open the box to ask the agent, with `question` in it to start from
    /// (see [`HistoryView::open_ask`]).
    WantsAgent { review: bool, question: Option<String> },
    /// Leave the view.
    Close,
}

/// Which part of the view the keys go to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Focus {
    Commits,
    Files,
    Diff,
}

/// What a search looks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SearchKind {
    /// Text in the commit lines (message, author, id, branch names).
    Text,
    /// Commits adding or removing the text (`git log -S`).
    Pickaxe,
}

/// The search being typed or in use.
struct Search {
    kind: SearchKind,
    text: LineInput,
    /// Still typing it.
    typing: bool,
    /// For a pickaxe search: the commits found (once git answered).
    found: Option<HashSet<String>>,
}

/// One row of the diff shown.
#[derive(Debug, Clone, PartialEq, Eq)]
struct DiffRow {
    kind: DiffRowKind,
    text: String,
    old_line: Option<usize>,
    new_line: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DiffRowKind {
    Hunk,
    Context,
    Added,
    Removed,
    Note,
}

/// The History view.
pub struct HistoryView {
    /// Where to look for the repository.
    folder: PathBuf,
    repo: Option<Repository>,
    /// Show every branch (`--all`).
    all: bool,
    /// Only the history of this path (relative to the repository).
    path: Option<String>,
    /// Which commits to show, and the filter line as typed (`f`).
    filter: LogFilter,
    filter_text: String,
    /// The filter line while it's being edited.
    filter_input: Option<LineInput>,
    /// How many commits to read.
    limit: usize,
    commits: Vec<Commit>,
    graph: Vec<GraphRow>,
    /// The selected commit's row.
    selected: usize,
    details: Option<CommitDetails>,
    /// The pull request being reviewed, and the box to ask the agent (see
    /// `review.rs`).
    review: Option<Review>,
    recent_list: Option<Vec<nt_session::recent_reviews::RecentReview>>,
    ask: Option<Ask>,
    /// The commit and line to show once the history is read.
    wanted: Option<LineOrigin>,
    /// The line to show once the file's diff is there.
    wanted_line: Option<usize>,
    /// The selected file of the commit.
    file: usize,
    diff: Vec<DiffRow>,
    /// The text panel: details, message and diff (see `text.rs`).
    text: Vec<TextRow>,
    /// The text selection: where it started and where it ends.
    selection: Option<(TextPosition, TextPosition)>,
    /// The left button is selecting text.
    selecting: bool,
    /// Top-left of the text panel in the window (for mouse positions).
    text_origin: Rc<Cell<Point<Pixels>>>,
    /// The right-click menu, a question before a git command, a name being
    /// typed (see `menu.rs`).
    menu: Option<Menu>,
    question: Option<Question>,
    prompt: Option<Prompt>,
    /// A git command running.
    git_task: Option<Task<()>>,
    /// It's a fetch.
    fetching: bool,
    /// The error shown is a git command's: the reload after it leaves it.
    keep_error: bool,
    /// The branch checked out (for the menu's labels).
    current_branch: String,
    /// The commit list's share of the height, and the files column's
    /// width (both dragged with the mouse).
    list_share: f32,
    files_width: f32,
    focus: Focus,
    search: Option<Search>,
    /// The last result or error: (text, is_error).
    message: Option<(String, bool)>,
    font: FontSettings,
    visible: bool,
    focus_handle: FocusHandle,
    list_scroll: UniformListScrollHandle,
    diff_scroll: UniformListScrollHandle,
    files_scroll: ScrollHandle,
    /// The text's sideways scroll, for lines wider than the panel: how
    /// wide the panel is, and the widest row, in columns.
    hscroll: HScroll,
    text_width: Rc<Cell<f32>>,
    widest: usize,
    /// How wide a comment's text may be (see `comments.rs`).
    card_columns: usize,
    /// The first diff row shown (moved by the keys in the diff).
    diff_top: usize,
    load_task: Option<Task<()>>,
    details_task: Option<Task<()>>,
    diff_task: Option<Task<()>>,
    search_task: Option<Task<()>>,
}

impl EventEmitter<HistoryEvent> for HistoryView {}

impl Focusable for HistoryView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl HistoryView {
    pub fn new(folder: &Path, font: FontSettings, cx: &mut Context<Self>) -> Self {
        Self {
            folder: folder.to_path_buf(),
            repo: None,
            all: true,
            path: None,
            filter: LogFilter::default(),
            filter_text: String::new(),
            filter_input: None,
            limit: PAGE,
            commits: Vec::new(),
            graph: Vec::new(),
            selected: 0,
            details: None,
            review: None,
            recent_list: None,
            ask: None,
            wanted: None,
            wanted_line: None,
            file: 0,
            diff: Vec::new(),
            text: Vec::new(),
            selection: None,
            selecting: false,
            text_origin: Rc::new(Cell::new(point(px(0.0), px(0.0)))),
            menu: None,
            question: None,
            prompt: None,
            git_task: None,
            fetching: false,
            keep_error: false,
            current_branch: String::new(),
            list_share: 0.55,
            files_width: 320.0,
            focus: Focus::Commits,
            search: None,
            message: None,
            font,
            visible: false,
            focus_handle: cx.focus_handle(),
            list_scroll: UniformListScrollHandle::new(),
            diff_scroll: UniformListScrollHandle::new(),
            files_scroll: ScrollHandle::new(),
            hscroll: HScroll::default(),
            text_width: Rc::default(),
            widest: 0,
            card_columns: 80,
            diff_top: 0,
            load_task: None,
            details_task: None,
            diff_task: None,
            search_task: None,
        }
    }

    /// Shows the repository containing `folder`, and only the history of
    /// `file` if one is given (else all of it). Reloads if either changed.
    pub fn show(&mut self, folder: &Path, file: Option<&Path>, cx: &mut Context<Self>) {
        let path = file.and_then(|file| {
            let root = nt_project::project_root_of(file.parent().unwrap_or(file));
            file.strip_prefix(root).ok().map(|path| path.to_string_lossy().into_owned())
        });
        self.wanted = None;
        self.show_path(folder, path, cx);
    }

    /// Shows the commit that wrote a line, at that line, among those that
    /// changed the file.
    pub fn show_line_change(&mut self, origin: &LineOrigin, cx: &mut Context<Self>) {
        // It may be one that the filter hides.
        self.filter = LogFilter::default();
        self.filter_text.clear();
        self.filter_input = None;
        self.search = None;
        self.wanted = Some(origin.clone());
        self.show_path(&origin.root, Some(origin.path.clone()), cx);
    }

    fn show_path(&mut self, folder: &Path, path: Option<String>, cx: &mut Context<Self>) {
        let changed = self.folder != folder || self.path != path;
        // One pull request stays open while you look elsewhere.
        if self.folder != folder || path.is_some() {
            self.save_review_place();
            self.recent_list = None;
            self.review = None;
            self.ask = None;
        }
        if self.folder != folder {
            self.repo = None;
        }
        self.folder = folder.to_path_buf();
        self.path = path;
        if changed {
            self.commits.clear();
            self.graph.clear();
            self.selected = 0;
            self.details = None;
            self.diff.clear();
            self.search = None;
            self.limit = PAGE;
        }
        self.visible = true;
        self.focus = if self.review.is_some() { Focus::Files } else { Focus::Commits };
        self.reload(cx);
    }

    /// The repository's folder.
    pub fn root(&self) -> Option<PathBuf> {
        self.repo.as_ref().map(|repo| repo.root().to_path_buf())
    }

    /// Hides the view (it does nothing while hidden).
    pub fn hide(&mut self) {
        self.save_review_place();
        self.recent_list = None;
        self.visible = false;
    }

    /// The options of the log shown.
    fn options(&self) -> LogOptions {
        LogOptions {
            all: self.all,
            range: self.review.as_ref().map(|review| (review.pr.base.clone(), review.pr.head.clone())),
            path: self.path.clone(),
            limit: self.limit,
            filter: self.filter.clone(),
        }
    }

    // ----- Loading ------------------------------------------------------------------

    /// Re-reads the log (keeping the selected commit if it's still there).
    fn reload(&mut self, cx: &mut Context<Self>) {
        let folder = self.folder.clone();
        let options = self.options();
        let work = cx.background_executor().spawn(async move {
            let repo = Repository::discover(&folder)?;
            let commits = repo.log(&options);
            let branch = repo.branch();
            Some((repo, commits.map(|commits| (commits, branch))))
        });
        self.load_task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.load_task = None;
                match result {
                    None => {
                        this.repo = None;
                        this.commits.clear();
                        this.graph.clear();
                        this.details = None;
                        this.diff.clear();
                        this.message = Some(("Not in a git repository".into(), true));
                    }
                    Some((repo, Ok((commits, branch)))) => {
                        if !this.find_wanted(&commits) {
                            return this.reload(cx);
                        }
                        this.current_branch = branch;
                        // Details may have changed (an amend, a reset).
                        this.details = None;
                        let wanted = this.wanted.as_ref().map(|wanted| wanted.commit.clone());
                        let selected_id = wanted.or_else(|| this.selected_commit().map(|commit| commit.id.clone()));
                        this.repo = Some(repo);
                        // Filtered commits skip their parents: the graph's
                        // lines would lead nowhere, so it's a plain list.
                        this.graph = if this.filter.is_active() {
                            commits
                                .iter()
                                .map(|_| GraphRow { column: 0, lines: Vec::new(), width: 1 })
                                .collect()
                        } else {
                            nt_git::graph(&commits)
                        };
                        this.commits = commits;
                        this.selected = selected_id
                            .and_then(|id| this.commits.iter().position(|c| c.id == id))
                            .unwrap_or(0);
                        if this.restore_recent_commit(cx) {
                            return;
                        }
                        let keep = std::mem::take(&mut this.keep_error);
                        if !keep && this.git_task.is_none() && this.message.as_ref().is_some_and(|m| m.1) {
                            this.message = None;
                        }
                        this.list_scroll
                            .scroll_to_item(this.selected, ScrollStrategy::Nearest);
                        this.load_details(cx);
                    }
                    Some((repo, Err(error))) => {
                        this.repo = Some(repo);
                        this.message = Some((format!("{error:#}"), true));
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Whether the commit to show is among `commits` (or there's none to
    /// show). If git left it out of the file's history, or it's further back
    /// than what was read, the next try is with everything.
    fn find_wanted(&mut self, commits: &[Commit]) -> bool {
        let Some(wanted) = &self.wanted else { return true };
        if commits.iter().any(|commit| commit.id == wanted.commit) {
            return true;
        }
        if self.path.is_none() && self.limit == EVERYTHING {
            let id: String = wanted.commit.chars().take(8).collect();
            self.message = Some((format!("Commit {id} isn't in the history"), true));
            self.keep_error = true;
            self.wanted = None;
            return true;
        }
        self.path = None;
        self.limit = EVERYTHING;
        false
    }

    /// The commit on the selected row.
    fn selected_commit(&self) -> Option<&Commit> {
        self.commits.get(self.selected)
    }

    /// Loads the selected commit's details and its first file's diff.
    fn load_details(&mut self, cx: &mut Context<Self>) {
        if let Some(pr) = self.whole() {
            self.details = Some(pr.changes.clone());
            self.details_task = None;
            self.file = 0;
            self.restore_recent_file();
            self.load_diff(cx);
            return self.rebuild_text();
        }
        let (Some(repo), Some(commit)) = (self.repo.clone(), self.selected_commit()) else {
            self.details = None;
            self.diff.clear();
            return;
        };
        let id = commit.id.clone();
        if self.details.as_ref().is_some_and(|details| details.id == id) {
            return;
        }
        let reviewing = self.review.is_some();
        let executor = cx.background_executor().clone();
        self.details_task = Some(cx.spawn(async move |this, cx| {
            executor.timer(DETAILS_DELAY).await;
            let work_id = id.clone();
            let result = executor
                .spawn(async move {
                    let mut details = repo.commit_details(&work_id)?;
                    if reviewing {
                        repo.count_lines(&mut details)?;
                        review::sort_files(&mut details.files);
                    }
                    anyhow::Ok(details)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.details_task = None;
                if this.selected_commit().map(|c| c.id.as_str()) != Some(id.as_str()) {
                    return;
                }
                match result {
                    Ok(details) => {
                        let wanted = this.wanted.take().filter(|wanted| wanted.commit == details.id);
                        this.wanted_line = wanted.as_ref().map(|wanted| wanted.line);
                        // In a file's history, that file first.
                        let path = wanted.map(|wanted| wanted.path).or_else(|| this.path.clone());
                        this.file = this.comment_file(&details).or_else(|| details.files.iter().position(|file| Some(&file.path) == path.as_ref())).unwrap_or(0);
                        this.details = Some(details);
                        this.restore_recent_file();
                        this.load_diff(cx);
                        this.rebuild_text();
                    }
                    Err(error) => this.message = Some((format!("{error:#}"), true)),
                }
                cx.notify();
            });
        }));
    }

    /// Loads the diff of the selected file of the commit.
    fn load_diff(&mut self, cx: &mut Context<Self>) {
        self.diff.clear();
        self.diff_top = 0;
        self.diff_scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.hscroll.set_offset(0.0);
        let (Some(repo), Some(details)) = (self.repo.clone(), self.details.clone()) else {
            return;
        };
        let Some(file) = details.files.get(self.file).cloned() else {
            return;
        };
        let wanted = (details.id.clone(), details.parents.clone(), self.file);
        let work = cx
            .background_executor()
            .spawn(async move { repo.commit_file_diff(&details, &file) });
        self.diff_task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.diff_task = None;
                let current = this.details.as_ref().map(|d| (d.id.clone(), d.parents.clone(), this.file));
                if current != Some(wanted) {
                    return;
                }
                this.diff = match result {
                    Ok(diff) => diff_rows(&diff),
                    Err(error) => vec![note(format!("{error:#}"))],
                };
                this.rebuild_text();
                this.go_to_wanted_line();
                this.highlight_comment();
                this.restore_recent_line();
                this.save_review_place();
                cx.notify();
            });
        }));
    }

    // ----- Moving around ------------------------------------------------------------

    /// Selects commit row `row` (clamped) and shows it.
    fn select(&mut self, row: usize, cx: &mut Context<Self>) {
        if self.commits.is_empty() {
            return;
        }
        let row = row.min(self.commits.len() - 1);
        let was_whole = self.review.as_mut().is_some_and(|review| {
            review.resume = None;
            std::mem::take(&mut review.whole)
        });
        if row != self.selected || was_whole {
            self.selected = row;
            if was_whole {
                self.details = None;
            }
            self.load_details(cx);
        }
        self.list_scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        // Near the end of what's loaded: read more.
        if row + 1 >= self.commits.len() && self.commits.len() >= self.limit {
            self.limit += PAGE;
            self.reload(cx);
        }
        cx.notify();
    }

    /// Selects file `index` of the commit.
    fn select_file(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(review) = &mut self.review {
            review.resume = None;
            // What was said about the last file.
            self.message.take_if(|(_, is_error)| !*is_error);
        }
        let count = self.details.as_ref().map_or(0, |details| details.files.len());
        if count == 0 {
            return;
        }
        let index = index.min(count - 1);
        self.show_file_row(index);
        self.wanted_line = None;
        if index != self.file || self.diff.is_empty() {
            self.file = index;
            self.hscroll.set_offset(0.0);
            self.load_diff(cx);
            self.rebuild_text();
        }
        cx.notify();
    }

    /// Rebuilds the text panel from the details and diff (clearing the
    /// selection).
    fn rebuild_text(&mut self) {
        self.selection = None;
        self.text = match &self.details {
            Some(details) => {
                let file = details.files.get(self.file).map(|file| match &file.old_path {
                    Some(old) => format!("{old} → {}", file.path),
                    None => file.path.clone(),
                });
                match self.whole() {
                    Some(_) => text::diff_only(&self.diff),
                    // In a review the file's name is above the diff.
                    None => text::rows(details, file.as_deref().filter(|_| self.review.is_none()), &self.diff),
                }
            }
            None => Vec::new(),
        };
        self.widest = self.text.iter().map(|row| row.prefix.chars().count() + row.len()).max().unwrap_or(0);
        self.place_cards();
    }

    /// The text position under the mouse at window `position` on row `row`.
    fn text_position(&self, row: usize, position: Point<Pixels>, window: &mut Window) -> TextPosition {
        let Some(line) = self.text.get(row) else {
            return (row, 0);
        };
        // Over a comment: the end of the line above it.
        if line.card.is_some() {
            let above = self.text[..row].iter().rposition(|row| row.card.is_none());
            return above.map_or((row, 0), |row| (row, self.text[row].len()));
        }
        let width = f32::from(CellMetrics::measure(&self.font, window).width).max(1.0);
        let x = f32::from(position.x - self.text_origin.get().x);
        // The prefix stays where it is; the text is scrolled under it.
        let text_x = (x / width - line.prefix.chars().count() as f32).max(0.0);
        let column = (text_x + self.hscroll.offset() / width + 0.5) as usize;
        (row, column.min(line.len()))
    }

    /// The left button went down on text row `row`: starts a selection (2
    /// clicks: the word; 3: the line; Shift: extends it).
    fn press_text(&mut self, row: usize, event: &gpui::MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let position = self.text_position(row, event.position, window);
        self.focus = Focus::Diff;
        self.selecting = true;
        let line = self.text.get(row).map(|line| (line.text.clone(), line.len()));
        self.selection = match (event.click_count, line) {
            (2, Some((text, _))) => {
                let word = text::word_at(&text, position.1);
                Some(((row, word.start), (row, word.end)))
            }
            (3.., Some((_, length))) => Some(((row, 0), (row, length))),
            _ if event.modifiers.shift => {
                let anchor = self.selection.map_or(position, |(anchor, _)| anchor);
                Some((anchor, position))
            }
            _ => Some((position, position)),
        };
        self.ask_about_selection();
        cx.notify();
    }

    /// The mouse moved over text row `row` while selecting.
    fn drag_text(&mut self, row: usize, event: &gpui::MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selecting {
            return;
        }
        if event.pressed_button != Some(gpui::MouseButton::Left) {
            self.selecting = false;
            return;
        }
        let position = self.text_position(row, event.position, window);
        if let Some((anchor, head)) = &mut self.selection
            && *head != position
        {
            *head = position;
            let _ = anchor;
            self.ask_about_selection();
            cx.notify();
        }
    }

    /// The selected text, if any.
    fn selected_text(&self) -> Option<String> {
        let (anchor, head) = self.selection?;
        if anchor == head {
            return None;
        }
        let (start, end) = text::ordered(anchor, head);
        Some(text::selected_text(&self.text, start, end))
    }

    /// Copies the selected text (or says there's none).
    fn copy_selection(&mut self, cx: &mut Context<Self>) {
        match self.selected_text() {
            Some(text) => {
                let lines = text.lines().count().max(1);
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                self.message = Some((
                    format!("Copied {lines} line{}", if lines == 1 { "" } else { "s" }),
                    false,
                ));
            }
            None => self.message = Some(("Select some text first".into(), true)),
        }
        cx.notify();
    }

    /// Copy (Ctrl+Shift+C, Ctrl+C, Cmd+C): the selection, else the id.
    /// Whether a search, filter or name is being typed.
    pub(super) fn is_typing(&self) -> bool {
        self.prompt.is_some()
            || self.filter_input.is_some()
            || self.search.as_ref().is_some_and(|search| search.typing)
    }

    /// Ctrl+V while typing: the clipboard's first line goes in.
    fn paste_action(&mut self, _: &crate::actions::Paste, _: &mut Window, cx: &mut Context<Self>) {
        let Some(line) = crate::line_input::clipboard_line(cx) else { return };
        if let Some(prompt) = &mut self.prompt {
            prompt.text.insert(&line);
        } else if let Some(input) = &mut self.filter_input {
            input.insert(&line);
        } else if let Some(search) = self.search.as_mut().filter(|search| search.typing) {
            search.text.insert(&line);
        } else {
            return;
        }
        cx.notify();
    }

    fn copy_action(&mut self, _: &crate::actions::Copy, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected_text().is_some() {
            self.copy_selection(cx);
        } else {
            self.copy_id(cx);
        }
    }

    /// Scrolls the text panel so row `top` is first.
    fn scroll_diff(&mut self, top: usize) {
        self.diff_top = top.min(self.text.len().saturating_sub(1));
        self.diff_scroll
            .scroll_to_item(self.diff_top, ScrollStrategy::Top);
    }

    fn toggle_all(&mut self, cx: &mut Context<Self>) {
        self.all = !self.all;
        self.limit = PAGE;
        self.reload(cx);
    }

    /// Shows the whole history again instead of one file's.
    fn clear_path(&mut self, cx: &mut Context<Self>) {
        self.path = None;
        self.limit = PAGE;
        self.reload(cx);
    }

    /// Applies filter line `text` (empty: no filter). A mistake in it is
    /// shown, and the line stays open to fix it.
    fn apply_filter(&mut self, text: &str, cx: &mut Context<Self>) {
        match filter::parse(text) {
            Ok(parsed) => {
                self.filter = parsed.filter;
                if parsed.path.is_some() {
                    self.path = parsed.path;
                }
                self.filter_text = text.trim().to_string();
                self.filter_input = None;
                self.limit = PAGE;
                self.message = None;
                self.reload(cx);
            }
            Err(error) => {
                self.message = Some((format!("Filter: {error}"), true));
                self.filter_input = Some(LineInput::new(text));
            }
        }
        cx.notify();
    }

    /// Removes the filter.
    fn clear_filter(&mut self, cx: &mut Context<Self>) {
        self.apply_filter("", cx);
    }

    fn copy_id(&mut self, cx: &mut Context<Self>) {
        let whole = self.whole().map(|pr| pr.head.clone());
        if let Some(id) = whole.or_else(|| self.selected_commit().map(|commit| commit.id.clone())) {
            cx.write_to_clipboard(ClipboardItem::new_string(id.clone()));
            self.message = Some((format!("Copied {id}"), false));
            cx.notify();
        }
    }

    /// Opens the selected file (as it is now) in the editor.
    fn open_file(&mut self, cx: &mut Context<Self>) {
        let (Some(repo), Some(details)) = (&self.repo, &self.details) else {
            return;
        };
        if let Some(file) = details.files.get(self.file) {
            let path = repo.root().join(&file.path);
            if path.is_file() {
                cx.emit(HistoryEvent::OpenFile(path));
            } else {
                self.message = Some((format!("{} doesn't exist any more", file.path), true));
                cx.notify();
            }
        }
    }

    // ----- Searching ----------------------------------------------------------------

    fn start_search(&mut self, kind: SearchKind, cx: &mut Context<Self>) {
        self.search = Some(Search {
            kind,
            text: LineInput::default(),
            typing: true,
            found: None,
        });
        self.focus = Focus::Commits;
        cx.notify();
    }

    /// Whether commit row `row` matches the search.
    fn matches(&self, row: usize) -> bool {
        let (Some(search), Some(commit)) = (&self.search, self.commits.get(row)) else {
            return false;
        };
        if search.text.text().is_empty() {
            return false;
        }
        match search.kind {
            SearchKind::Text => commit_matches(commit, search.text.text()),
            SearchKind::Pickaxe => search
                .found
                .as_ref()
                .is_some_and(|found| found.contains(&commit.id)),
        }
    }

    /// Selects the next (or previous) matching commit, wrapping around.
    fn next_match(&mut self, forward: bool, cx: &mut Context<Self>) {
        let count = self.commits.len();
        if count == 0 {
            return;
        }
        let found = (1..=count)
            .map(|step| {
                if forward {
                    (self.selected + step) % count
                } else {
                    (self.selected + count - step % count) % count
                }
            })
            .find(|&row| self.matches(row));
        match found {
            Some(row) => {
                self.select(row, cx);
                self.list_scroll.scroll_to_item(row, ScrollStrategy::Center);
            }
            None => {
                self.message = Some(("No matching commit".into(), true));
                cx.notify();
            }
        }
    }

    /// Enter in the search box: a text search jumps to the next match; a
    /// pickaxe search asks git first.
    fn finish_search(&mut self, cx: &mut Context<Self>) {
        let Some(search) = &mut self.search else { return };
        search.typing = false;
        if search.text.text().is_empty() {
            self.search = None;
            return cx.notify();
        }
        match search.kind {
            SearchKind::Text => self.next_match(true, cx),
            SearchKind::Pickaxe => {
                let (Some(repo), text) = (self.repo.clone(), search.text.text().to_string()) else {
                    return;
                };
                let options = self.options();
                self.message = Some((format!("Looking for commits changing \"{text}\"…"), false));
                let work = cx
                    .background_executor()
                    .spawn(async move { repo.log_pickaxe(&options, &text) });
                self.search_task = Some(cx.spawn(async move |this, cx| {
                    let result = work.await;
                    let _ = this.update(cx, |this, cx| {
                        this.search_task = None;
                        match result {
                            Ok(ids) => {
                                let count = ids.len();
                                if let Some(search) = &mut this.search {
                                    search.found = Some(ids.into_iter().collect());
                                }
                                this.message = Some((format!("{count} commits found"), false));
                                // Start from the top: the newest match.
                                this.selected = this.commits.len().saturating_sub(1);
                                this.next_match(true, cx);
                            }
                            Err(error) => this.message = Some((format!("{error:#}"), true)),
                        }
                        cx.notify();
                    });
                }));
                cx.notify();
            }
        }
    }

    // ----- Keys ---------------------------------------------------------------------

    /// A key while a name, the filter line or a search is being typed.
    /// Returns whether it was for them.
    fn type_line(&mut self, keystroke: &gpui::Keystroke, cx: &mut Context<Self>) -> bool {
        if let Some(prompt) = &mut self.prompt {
            match prompt.text.key(keystroke) {
                LineKey::Cancel => self.prompt = None,
                LineKey::Submit => self.submit_prompt(cx),
                LineKey::Changed => {}
                LineKey::Ignored => return false,
            }
        } else if let Some(input) = &mut self.filter_input {
            match input.key(keystroke) {
                LineKey::Cancel => self.filter_input = None,
                LineKey::Submit => {
                    let text = input.text().to_string();
                    self.apply_filter(&text, cx);
                }
                LineKey::Changed => {}
                LineKey::Ignored => return false,
            }
        } else if let Some(search) = self.search.as_mut().filter(|search| search.typing) {
            match search.text.key(keystroke) {
                LineKey::Cancel => self.search = None,
                LineKey::Submit => self.finish_search(cx),
                LineKey::Changed => {}
                LineKey::Ignored => return false,
            }
        } else {
            return false;
        }
        cx.notify();
        true
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus_handle.is_focused(window) {
            return; // For the box to ask the agent.
        }
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        // Before the shortcuts: Ctrl+← → and the like edit the line.
        let asking = self.menu.is_some() || self.question.is_some();
        if !asking && self.type_line(keystroke, cx) {
            return cx.stop_propagation();
        }
        if modifiers.control || modifiers.platform || modifiers.alt {
            return; // Shortcuts are for the app.
        }
        let key = if keystroke.key.chars().count() > 1 {
            keystroke.key.as_str()
        } else {
            keystroke.key_char.as_deref().unwrap_or(keystroke.key.as_str())
        };

        // The menu, a question: they take every key.
        if self.menu.is_some() {
            match key {
                "j" | "down" => self.move_in_menu(true),
                "k" | "up" => self.move_in_menu(false),
                "enter" => {
                    let index = self.menu.as_ref().map_or(0, |menu| menu.selected);
                    self.pick(index, window, cx);
                }
                _ => self.menu = None,
            }
            cx.stop_propagation();
            return cx.notify();
        }
        if self.question.is_some() {
            self.answer(matches!(key, "y" | "enter"), cx);
            return cx.stop_propagation();
        }
        let rows = self.page_rows(window);
        match (self.focus, key) {
            // Anywhere.
            (_, "a") if self.review.is_none() => self.toggle_all(cx),
            (_, "r") | (_, "f5") => self.refresh(cx),
            (_, "p") => self.choose_pull_request(cx),
            (_, "U") => self.fetch_all(cx),
            (_, "/") => self.start_search(SearchKind::Text, cx),
            (_, "S") => self.start_search(SearchKind::Pickaxe, cx),
            (_, "n") if self.search.is_some() => self.next_match(true, cx),
            (_, "N") if self.search.is_some() => self.next_match(false, cx),
            (_, "y") if self.selected_text().is_some() => self.copy_selection(cx),
            (_, "y") => self.copy_id(cx),
            (_, "escape") if self.selection.is_some_and(|(a, h)| a != h) => {
                self.selection = None;
                self.ask_about_selection();
            }
            (_, "o") => self.open_file(cx),
            (_, "f") => {
                self.filter_input = Some(LineInput::new(self.filter_text.clone()));
                self.search = None;
            }
            (_, "F") if self.filter.is_active() => self.clear_filter(cx),
            (_, "F") if self.path.is_some() => self.clear_path(cx),
            (_, "F") if self.review.is_some() => self.leave_review(cx),
            (_, "q") => cx.emit(HistoryEvent::Close),
            // A pull request: its commits are a list that opens over the files.
            (Focus::Commits, "s") if self.review.is_some() => self.focus = Focus::Files,
            (_, "s") if self.review.is_some() => self.focus = Focus::Commits,
            (Focus::Files | Focus::Diff, "space") if self.review.is_some() => self.reviewed_next(cx),
            (_, "c") if self.review.is_some() => self.comment_here(window, cx),
            (_, "]") if self.review.is_some() => self.next_change(true, cx),
            (_, "[") if self.review.is_some() => self.next_change(false, cx),
            (_, "escape") if self.search.is_some() => self.search = None,
            (Focus::Commits | Focus::Diff, "escape") if self.review.is_some() => self.focus = Focus::Files,
            (Focus::Commits, "escape") => cx.emit(HistoryEvent::Close),
            (Focus::Files, "escape") if self.review.is_some() => cx.emit(HistoryEvent::Close),
            (_, "escape") | (Focus::Files, "h") | (Focus::Files, "left") => {
                self.focus = Focus::Commits;
            }
            // Sideways; at the left edge, back to the files.
            (Focus::Diff, "l") | (Focus::Diff, "right") => self.hscroll.scroll_by(SIDEWAYS_STEP),
            (Focus::Diff, "h") | (Focus::Diff, "left") if self.hscroll.offset() > 0.0 => {
                self.hscroll.scroll_by(-SIDEWAYS_STEP);
            }
            (Focus::Diff, "h") | (Focus::Diff, "left") => self.focus = Focus::Files,
            (Focus::Commits, "tab") | (Focus::Commits, "enter") | (Focus::Commits, "l") => {
                self.focus = Focus::Files;
            }
            (Focus::Files, "tab") | (Focus::Files, "enter") | (Focus::Files, "l") => {
                self.focus = Focus::Diff;
            }
            (Focus::Diff, "tab") if self.review.is_some() => self.focus = Focus::Files,
            (Focus::Diff, "tab") => self.focus = Focus::Commits,

            // The commits; over them, all a pull request's changes.
            (Focus::Commits, "j") | (Focus::Commits, "down") if self.whole().is_some() => self.select(0, cx),
            (Focus::Commits, "k") | (Focus::Commits, "up") if self.selected == 0 && self.review.is_some() => {
                self.select_whole(cx);
            }
            (Focus::Commits, "j") | (Focus::Commits, "down") => self.select(self.selected + 1, cx),
            (Focus::Commits, "k") | (Focus::Commits, "up") => {
                self.select(self.selected.saturating_sub(1), cx);
            }
            (Focus::Commits, "pagedown") => self.select(self.selected + rows, cx),
            (Focus::Commits, "pageup") => self.select(self.selected.saturating_sub(rows), cx),
            (Focus::Commits, "g") | (Focus::Commits, "home") => self.select(0, cx),
            (Focus::Commits, "G") | (Focus::Commits, "end") => self.select(usize::MAX, cx),

            // The files.
            (Focus::Files, "j") | (Focus::Files, "down") => self.select_file(self.file + 1, cx),
            (Focus::Files, "k") | (Focus::Files, "up") => {
                self.select_file(self.file.saturating_sub(1), cx);
            }

            // The diff; a pull request's has a cursor, to comment on a line.
            (Focus::Diff, "j") | (Focus::Diff, "down") if self.review.is_some() => self.move_cursor(1),
            (Focus::Diff, "k") | (Focus::Diff, "up") if self.review.is_some() => self.move_cursor(-1),
            (Focus::Diff, "pagedown") | (Focus::Diff, "d") if self.review.is_some() => self.move_cursor(rows as isize),
            (Focus::Diff, "pageup") | (Focus::Diff, "u") if self.review.is_some() => self.move_cursor(-(rows as isize)),
            (Focus::Diff, "g") if self.review.is_some() => self.move_cursor(isize::MIN),
            (Focus::Diff, "G") if self.review.is_some() => self.move_cursor(isize::MAX),
            (Focus::Diff, "j") | (Focus::Diff, "down") => self.scroll_diff(self.diff_top + 1),
            (Focus::Diff, "k") | (Focus::Diff, "up") => {
                self.scroll_diff(self.diff_top.saturating_sub(1));
            }
            (Focus::Diff, "pagedown") | (Focus::Diff, "d") => self.scroll_diff(self.diff_top + rows),
            (Focus::Diff, "pageup") | (Focus::Diff, "u") => {
                self.scroll_diff(self.diff_top.saturating_sub(rows));
            }
            (Focus::Diff, "g") => self.scroll_diff(0),
            (Focus::Diff, "G") => self.scroll_diff(usize::MAX),
            // Next / previous file, from the diff.
            (Focus::Diff, "J") => self.select_file(self.file + 1, cx),
            (Focus::Diff, "K") => self.select_file(self.file.saturating_sub(1), cx),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// About how many rows a page is (half the window: each half shows
    /// about that many).
    fn page_rows(&self, window: &Window) -> usize {
        let row = f32::from(self.font.row_height()).max(1.0);
        ((f32::from(window.viewport_size().height) / 2.0 / row) as usize)
            .saturating_sub(2)
            .max(1)
    }
}

/// Whether `commit` matches a text search (case-insensitive).
fn commit_matches(commit: &Commit, text: &str) -> bool {
    let text = text.to_lowercase();
    commit.subject.to_lowercase().contains(&text)
        || commit.author.to_lowercase().contains(&text)
        || commit.id.starts_with(&text)
        || commit
            .refs
            .iter()
            .any(|label| label.name.to_lowercase().contains(&text))
}

/// A diff as rows to draw: each hunk's header, then its lines.
fn diff_rows(diff: &nt_git::FileDiff) -> Vec<DiffRow> {
    if diff.binary {
        return vec![note("Binary file".into())];
    }
    if diff.hunks.is_empty() {
        return vec![note("No changes to show (a mode change, or an empty file)".into())];
    }
    let mut rows = Vec::new();
    for hunk in &diff.hunks {
        rows.push(DiffRow {
            kind: DiffRowKind::Hunk,
            text: hunk.header.clone(),
            old_line: None,
            new_line: None,
        });
        for line in &hunk.lines {
            rows.push(DiffRow {
                kind: match line.kind {
                    LineKind::Added => DiffRowKind::Added,
                    LineKind::Removed => DiffRowKind::Removed,
                    LineKind::Context => DiffRowKind::Context,
                    LineKind::NoNewline => DiffRowKind::Note,
                },
                text: line.text.clone(),
                old_line: line.old_line,
                new_line: line.new_line,
            });
        }
    }
    rows
}

fn note(text: String) -> DiffRow {
    DiffRow {
        kind: DiffRowKind::Note,
        text,
        old_line: None,
        new_line: None,
    }
}

/// How long ago `time` (seconds since 1970) was, short: "5m", "3h", "2d",
/// "4w", "7mo", "2y".
pub fn ago(time: i64, now: i64) -> String {
    let seconds = (now - time).max(0);
    let minutes = seconds / 60;
    let hours = minutes / 60;
    let days = hours / 24;
    match () {
        _ if minutes < 1 => "now".into(),
        _ if hours < 1 => format!("{minutes}m"),
        _ if days < 1 => format!("{hours}h"),
        _ if days < 14 => format!("{days}d"),
        _ if days < 60 => format!("{}w", days / 7),
        _ if days < 365 => format!("{}mo", days / 30),
        _ => format!("{}y", days / 365),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ages_are_short() {
        assert_eq!(ago(0, 30), "now");
        assert_eq!(ago(0, 5 * 60), "5m");
        assert_eq!(ago(0, 3 * 3600), "3h");
        assert_eq!(ago(0, 3 * 86_400), "3d");
        assert_eq!(ago(0, 30 * 86_400), "4w");
        assert_eq!(ago(0, 200 * 86_400), "6mo");
        assert_eq!(ago(0, 800 * 86_400), "2y");
    }

    #[test]
    fn text_search_looks_at_messages_authors_ids_and_refs() {
        let commit = Commit {
            id: "abc123".into(),
            parents: Vec::new(),
            refs: vec![nt_git::RefLabel {
                kind: nt_git::RefKind::Branch,
                name: "feature/lanes".into(),
            }],
            author: "Ann".into(),
            email: String::new(),
            time: 0,
            subject: "Fix the Graph".into(),
        };
        assert!(commit_matches(&commit, "graph"));
        assert!(commit_matches(&commit, "ann"));
        assert!(commit_matches(&commit, "abc"));
        assert!(commit_matches(&commit, "lanes"));
        assert!(!commit_matches(&commit, "zzz"));
    }
}
