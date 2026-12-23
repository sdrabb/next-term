//! Reviewing a pull request in the History view, and asking an AI agent
//! about what's shown.
//!
//! `p` (or "Review PR…") takes a number, or the pull request's web page,
//! and fetches it (see `nt_git::pull_request`; no branch is made). Then:
//!
//! ```text
//! ┌ PR 12  3 commits into origin/main      ▰▰▱ 3 of 7 files  Comments 1 … Close PR ┐
//! ├────────────────────┬───────────────────────────────────────────────────────────┤
//! │ All changes      ▾ │ M src/tabs.rs +11 −13        1 of 7  [Reviewed, next file] │
//! │ src                │   96   96     /// Moves focus                              │
//! │ ☐ tabs.rs  1 +11−13│   99      -       match self.tree                          │
//! │ ☑ tree.rs    +24 −6│       99 +       let Some(pane) =                          │
//! │ docs               │        ╭ Your comment · line 99 ──────╮                    │
//! │ ☐ GUIDE.md    +6 −2│        ╰ Edit  Resolve  Ask the agent ╯                    │
//! └────────────────────┴───────────────────────────────────────────────────────────┘
//! ```
//!
//! "All changes" opens the list of its commits, to read one alone: it's open
//! while the keys go to it ([`Focus::Commits`]).
//!
//! Ctrl+Shift+L opens a box to ask the agent about the selected lines, or
//! about the commit or pull request shown. The workspace passes the
//! question on, and shows the agent beside the history (see
//! `workspace/agent.rs`). Ctrl+click on a place in its answer shows it here.

use std::path::{Path, PathBuf};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Context, DragMoveEvent, Entity, Focusable as _, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, ScrollStrategy, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window, div, px, uniform_list,
};
use nt_git::{CommitDetails, CommitFile, PullRequest, parse_pull_request};
use nt_session::review_comments::{self, ReviewedFiles};
use nt_session::recent_reviews::{Place, RecentReview};

use super::menu::{Op, Prompt};
use super::render::{FilesSplit, split_handle, status_color};
use super::text::{self, TextStyle};
use super::{Focus, HistoryEvent, HistoryView, PAGE};
use crate::editor_view::ask_card;
use crate::font::CellMetrics;
use crate::line_input::LineInput;
use crate::text_area::{TextArea, TextAreaEvent};
use crate::workspace::{fenced, printable};
use crate::{chrome, syntax_theme};

/// What "Review with the agent" writes in the box, to change or to send.
const REVIEW: &str = "Review this pull request. Look for bugs, risky changes and missing tests, and give the file and line of each finding (like src/main.rs:12). Don't change any files.";

/// The pull request being reviewed.
pub(super) struct Review {
    pub pr: PullRequest,
    /// The branch it goes to, as it was typed.
    pub(super) target: Option<String>,
    /// All its changes are shown, not one commit's.
    pub whole: bool,
    pub reviewed: ReviewedFiles,
    marks_path: Option<PathBuf>,
    pub comments: super::comments::Comments,
    pub resume: Option<Place>,
    pub last_saved: Option<RecentReview>,
    pub unlisted: bool,
}

/// The open box.
pub(super) struct Ask {
    /// What it's about: in a few words, and for the agent.
    about: About,
    agent: String,
    input: Entity<TextArea>,
    /// The question is on its way to the agent.
    asking: bool,
    _subscription: Subscription,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct About {
    label: String,
    prompt: String,
}

impl HistoryView {
    /// Whether a pull request is shown.
    pub fn is_reviewing(&self) -> bool {
        self.review.is_some()
    }

    fn is_reviewed(&self, index: usize) -> bool {
        let file = self.details.as_ref().and_then(|details| details.files.get(index));
        self.review.as_ref().zip(file).is_some_and(|(review, file)| review.reviewed.contains(&file.path, &file.version))
    }

    /// Ticks file `index`, or not any more. Returns whether that's saved.
    pub(super) fn toggle_reviewed(&mut self, index: usize, cx: &mut Context<Self>) -> bool {
        let checked = !self.is_reviewed(index);
        let file = self.details.as_ref().and_then(|details| details.files.get(index));
        let Some((review, file)) = self.review.as_mut().zip(file) else { return false };
        cx.notify();
        let Some(path) = &review.marks_path else {
            self.message = Some(("No local state directory for review marks".into(), true));
            return false;
        };
        match ReviewedFiles::set_saved(path, &file.path, &file.version, checked) {
            Ok(marks) => {
                review.reviewed = marks;
                true
            }
            Err(error) => {
                self.message = Some((format!("Couldn't save review mark: {error:#}"), true));
                false
            }
        }
    }

    /// Space: ticks the file shown and goes to the next one to read. A
    /// ticked one is unticked, and stays.
    pub(super) fn reviewed_next(&mut self, cx: &mut Context<Self>) {
        let was = self.is_reviewed(self.file);
        if !self.toggle_reviewed(self.file, cx) || was {
            return;
        }
        let count = self.details.as_ref().map_or(0, |details| details.files.len());
        match next_unread(self.file, count, |index| self.is_reviewed(index)) {
            Some(next) => self.select_file(next, cx),
            None => {
                let of = if self.whole().is_some() { "this pull request" } else { "this commit" };
                self.message = Some((format!("You've reviewed every file of {of}"), false));
            }
        }
    }

    // ----- The cursor in the diff -----------------------------------------------------

    /// The line with the cursor: where a click or the keys left it. (With
    /// text selected there's none.)
    pub(super) fn cursor_row(&self) -> Option<usize> {
        self.review.as_ref()?;
        let (anchor, head) = self.selection?;
        (anchor == head && self.text.get(head.0)?.line.is_some()).then_some(head.0)
    }

    /// The first row on screen.
    pub(super) fn first_row(&self) -> usize {
        let scroll = self.diff_scroll.0.borrow();
        if scroll.deferred_scroll_to_item.is_some() {
            return self.diff_top;
        }
        (-f32::from(scroll.base_handle.offset().y) / f32::from(self.font.row_height()).max(1.0)).max(0.0) as usize
    }

    fn put_cursor(&mut self, row: usize) {
        self.selection = Some(((row, 0), (row, 0)));
        self.diff_top = row;
        self.ask_about_selection();
    }

    /// Moves the cursor `by` lines of code, over what isn't one.
    pub(super) fn move_cursor(&mut self, by: isize) {
        let lines: Vec<usize> = (0..self.text.len()).filter(|row| self.text[*row].line.is_some()).collect();
        let Some(last) = lines.len().checked_sub(1) else { return };
        let to = match self.selection {
            Some((_, (row, _))) => {
                let at = lines.partition_point(|line| *line < row).min(last);
                at.saturating_add_signed(by).min(last)
            }
            // None yet: it starts at the top of what's on screen.
            None if by.unsigned_abs() > lines.len() => 0usize.saturating_add_signed(by).min(last),
            None => lines.partition_point(|line| *line < self.first_row()).min(last),
        };
        let row = lines[to];
        self.put_cursor(row);
        // With what's around it that the cursor can't go to: a comment under
        // the line, a header over the first one.
        let show = if to == 0 {
            0
        } else if by > 0 {
            lines.get(to + 1).map_or(self.text.len(), |next| *next) - 1
        } else {
            row
        };
        self.diff_scroll.scroll_to_item(show, ScrollStrategy::Nearest);
    }

    /// `]` / `[`: to the next (previous) change of the file.
    pub(super) fn next_change(&mut self, forward: bool, cx: &mut Context<Self>) {
        let from = self.selection.map(|(_, (row, _))| row);
        match change_from(&self.text, from.or_else(|| self.first_row().checked_sub(1)), forward) {
            Some(row) => {
                self.focus = Focus::Diff;
                self.put_cursor(row);
                self.diff_scroll.scroll_to_item(row, ScrollStrategy::Center);
            }
            None => {
                let which = if forward { "last" } else { "first" };
                self.message = Some((format!("That's the {which} change of this file"), false));
            }
        }
        cx.notify();
    }

    /// The pull request, if all its changes are shown.
    pub(super) fn whole(&self) -> Option<&PullRequest> {
        self.review.as_ref().filter(|review| review.whole).map(|review| &review.pr)
    }

    /// `p`: asks which pull request.
    pub(super) fn choose_pull_request(&mut self, cx: &mut Context<Self>) {
        self.prompt = Some(Prompt { label: "Review PR", text: LineInput::default(), op: Op::Review(0) });
        cx.notify();
    }

    /// What was typed for it: a number or a web page, maybe a branch.
    pub(super) fn submit_pull_request(&mut self, text: &str, cx: &mut Context<Self>) {
        match parse_pull_request(text) {
            Some((number, target)) => self.review(number, target, cx),
            None => {
                self.message = Some(("Type the PR's number (12), or paste its web page".into(), true));
                self.prompt = Some(Prompt { label: "Review PR", text: LineInput::new(text), op: Op::Review(0) });
            }
        }
    }

    /// Fetches pull request `number` and shows it.
    pub(super) fn review(&mut self, number: u64, target: Option<String>, cx: &mut Context<Self>) {
        self.open_review(number, target, None, cx);
    }

    pub(super) fn open_review(&mut self, number: u64, target: Option<String>, resume: Option<Place>, cx: &mut Context<Self>) {
        let Some(repo) = self.repo.clone().filter(|_| self.git_task.is_none()) else { return };
        self.save_review_place();
        self.message = Some((format!("Fetching PR {number}…"), false));
        let folder = self.folder.clone();
        let root = repo.root().to_path_buf();
        let work = {
            let target = target.clone();
            cx.background_executor().spawn(async move { repo.fetch_pull_request(number, target.as_deref()) })
        };
        self.git_task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.git_task = None;
                if this.folder != folder {
                    return; // Another repository's shown by now.
                }
                match result {
                    Ok(mut pr) => {
                        sort_files(&mut pr.changes.files);
                        this.save_review_place();
                        this.message = None;
                        this.path = None;
                        this.search = None;
                        this.filter = Default::default();
                        this.filter_text.clear();
                        this.limit = PAGE;
                        this.focus = Focus::Files;
                        let previous = this.review.take().filter(|r| r.pr.number == pr.number && r.pr.url == pr.url);
                        let mut comments = super::comments::Comments::load(&root, &pr);
                        if let Some(error) = &comments.error {
                            this.message = Some((error.clone(), true));
                            this.keep_error = true;
                        }
                        let marks_path = review_comments::path(&root, pr.number, pr.url.as_deref())
                            .map(|p| p.with_extension("reviewed.json"));
                        let loaded = marks_path.as_ref().map_err(|e| e.to_string())
                            .and_then(|p| ReviewedFiles::load(p).map_err(|e| e.to_string()));
                        let previous_marks = previous.map(|r| {
                            comments.restore_panel(r.comments, cx);
                            r.reviewed
                        });
                        let reviewed = loaded.unwrap_or_else(|error| {
                            this.message = Some((format!("Couldn't load review marks: {error}"), true));
                            this.keep_error = true;
                            previous_marks.unwrap_or_default()
                        });
                        this.menu = None;
                        this.wanted = None;
                        this.wanted_line = None;
                        this.details = None;
                        this.details_task = None;
                        this.diff_task = None;
                        this.recent_list = None;
                        this.review = Some(Review { pr, target, whole: true, reviewed, marks_path: marks_path.ok(), comments,
                            resume, last_saved: None, unlisted: false });
                        this.reload(cx);
                    }
                    Err(error) => this.message = Some((format!("{error:#}").replace('\n', " "), true)),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// `r`: reads the history again; a pull request is fetched again, as it
    /// may have new commits.
    pub(super) fn refresh(&mut self, cx: &mut Context<Self>) {
        match &self.review {
            Some(review) => self.review(review.pr.number, review.target.clone(), cx),
            None => self.reload(cx),
        }
    }

    /// Back to the whole history.
    pub(super) fn leave_review(&mut self, cx: &mut Context<Self>) {
        self.save_review_place();
        self.review = None;
        self.focus = Focus::Commits;
        // Read again, with what a commit shows outside a review.
        self.details = None;
        self.limit = PAGE;
        self.reload(cx);
    }

    /// Shows all the pull request's changes.
    pub(super) fn select_whole(&mut self, cx: &mut Context<Self>) {
        if let Some(review) = self.review.as_mut().filter(|review| !review.whole) {
            review.resume = None;
            review.whole = true;
            self.details = None;
            self.load_details(cx);
            cx.notify();
        }
    }

    /// Shows line `line` of the file an agent named, if it's one of those
    /// changed. (It has read the last version: in a pull request, that's
    /// where all its changes are.) The keys go to it then, to ask about it.
    pub fn show_place(&mut self, path: &str, line: Option<usize>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let in_review = self.review.as_ref().and_then(|review| file_named(&review.pr.changes, path));
        let file = match in_review {
            Some(file) => {
                self.select_whole(cx);
                Some(file)
            }
            None => self.details.as_ref().and_then(|details| file_named(details, path)),
        };
        let Some(file) = file else { return false };
        self.select_file(file, cx);
        self.focus = Focus::Diff;
        window.focus(&self.focus_handle, cx);
        self.wanted_line = line;
        if self.diff_task.is_none() {
            self.go_to_wanted_line();
        }
        cx.notify();
        true
    }

    /// Scrolls to the line looked for, once its diff is there, and selects
    /// it.
    pub(super) fn go_to_wanted_line(&mut self) {
        let Some(line) = self.wanted_line.take() else { return };
        let rows = self.text.iter().enumerate().filter(|(_, row)| row.style != TextStyle::Removed);
        let Some((row, _)) = rows.filter_map(|(index, row)| Some((index, row.line?))).min_by_key(|(_, at)| at.abs_diff(line)) else {
            return;
        };
        self.diff_top = row.saturating_sub(4);
        self.diff_scroll.scroll_to_item(row, ScrollStrategy::Center);
        self.selection = Some(((row, 0), (row, self.text[row].len())));
    }

    // ----- Asking the agent -----------------------------------------------------------

    /// What a question is about: the selected lines, or else the commit or
    /// pull request shown.
    fn about(&self) -> Option<About> {
        let details = self.details.as_ref()?;
        let (label, what) = match (self.whole(), &self.review) {
            (Some(pr), _) => {
                let into = pr.target.as_ref().map(|target| format!(" into {target}")).unwrap_or_default();
                let (base, head) = (&pr.base, &pr.head);
                let what = format!(
                    "Pull request {}{into}. No branch here has it: read it with `git diff {base} {head}` and `git log {base}..{head}`, and a file of it with `git show {head}:PATH`.",
                    pr.number
                );
                (format!("PR {}", pr.number), what)
            }
            (None, review) => {
                let short = &details.id[..details.id.len().min(12)];
                let subject = details.message.lines().next().unwrap_or_default();
                let of = review.as_ref().map(|review| format!(" of pull request {}", review.pr.number)).unwrap_or_default();
                (format!("commit {}", &short[..short.len().min(8)]), format!("Commit {short}{of}, “{subject}” (`git show {short}`)."))
            }
        };
        let what = printable(&what);
        let selected = self.selection.filter(|(anchor, head)| anchor != head).map(|(anchor, head)| text::ordered(anchor, head));
        let Some((start, end)) = selected else { return Some(About { label, prompt: what + "\n" }) };
        // Whole lines, but not one that's only reached at its start.
        let last = if end.1 == 0 && end.0 > start.0 { end.0 - 1 } else { end.0 };
        let rows: Vec<_> = self.text.get(start.0..=last)?.iter().filter(|row| row.card.is_none()).collect();
        let selection = text::selected_text(&self.text, start, end);
        let what = format!("{what}\nSelected text:\n{}", fenced(&selection, ""));
        let lines: Vec<String> = rows.iter().map(|row| row.as_diff()).collect();
        let count = if lines.len() == 1 { "1 line".to_string() } else { format!("{} lines", lines.len()) };
        let numbers: Vec<usize> = rows.iter().filter_map(|row| row.line).collect();
        let file = details.files.get(self.file).filter(|_| !numbers.is_empty());
        Some(match file {
            Some(file) => {
                let place = format!("{}:{}", file.path, numbers[0]);
                About {
                    label: format!("{count} of {} in {label}", file.path),
                    prompt: format!("{what}\nThese lines of its diff, at {}:\n{}", printable(&place), fenced(&lines.join("\n"), "diff")),
                }
            }
            None => About { label: format!("{count} of {label}"), prompt: format!("{what}\nThis part of it:\n{}", fenced(&lines.join("\n"), "")) },
        })
    }

    /// Opens the box to ask `agent`, with `question` in it; for a `review`,
    /// with what to ask for. Returns false if nothing's shown to ask about.
    pub fn open_ask(&mut self, agent: String, review: bool, question: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if review {
            self.selection = None;
            self.select_whole(cx);
        }
        let Some(about) = self.about() else { return false };
        // Opened again: the question typed so far stays.
        let input = match self.ask.take() {
            Some(ask) => ask.input,
            None => cx.new(|cx| TextArea::for_question("What do you want to know?", cx)),
        };
        let start = question.or_else(|| review.then(|| REVIEW.to_string()));
        if let Some(start) = start.filter(|_| input.read(cx).text().trim().is_empty()) {
            input.update(cx, |input, cx| input.set_text(start, cx));
        }
        let subscription = cx.subscribe_in(&input, window, |this, input, event, window, cx| match event {
            TextAreaEvent::Submit => {
                let question = input.read(cx).text().trim().to_string();
                let root = this.repo.as_ref().map(|repo| repo.root().to_path_buf()).unwrap_or_default();
                if let Some(ask) = this.ask.as_ref().filter(|ask| !ask.asking) {
                    cx.emit(HistoryEvent::Ask { about: ask.about.prompt.clone(), root, question });
                }
            }
            TextAreaEvent::Cancel => this.close_ask(window, cx),
        });
        window.focus(&input.focus_handle(cx), cx);
        self.ask = Some(Ask { about, agent, input, asking: false, _subscription: subscription });
        cx.notify();
        true
    }

    /// The selection changed: with the box open, the question is about that
    /// now.
    pub(super) fn ask_about_selection(&mut self) {
        if self.ask.as_ref().is_none_or(|ask| ask.asking) {
            return;
        }
        let about = self.about();
        if let (Some(ask), Some(about)) = (&mut self.ask, about) {
            ask.about = about;
        }
    }

    /// While the question is on its way, the box takes no other.
    pub fn set_asking(&mut self, asking: bool, cx: &mut Context<Self>) {
        if let Some(ask) = &mut self.ask {
            ask.asking = asking;
            cx.notify();
        }
    }

    /// Closes the box; the history gets the keys again, if the box had them.
    pub fn close_ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ask) = self.ask.take() {
            if ask.input.focus_handle(cx).is_focused(window) {
                window.focus(&self.focus_handle, cx);
            }
            cx.notify();
        }
    }

    // ----- Drawing --------------------------------------------------------------------

    /// The box, under everything else.
    pub(super) fn render_ask(&self) -> Option<AnyElement> {
        let ask = self.ask.as_ref()?;
        let card = ask_card(&ask.agent, &ask.about.label, &ask.input, ask.asking);
        Some(div().flex_shrink_0().p_2().child(card.max_w(px(760.0))).into_any_element())
    }

    /// The line at the top: which pull request, how far you are, and what to
    /// do with it.
    pub(super) fn render_review_header(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let review = self.review.as_ref()?;
        let pr = &review.pr;
        let commits = if self.filter.is_active() { None } else { Some(self.commits.as_slice()) };
        // Git doesn't know its title: a single commit's says the same.
        let title = match commits {
            Some([only]) => only.subject.clone(),
            Some(commits) if !commits.is_empty() => format!("{} commits", commits.len()),
            _ => "Pull request".to_string(),
        };
        let into = pr.target.as_ref().map(|target| format!("into {target}"));
        let total = pr.changes.files.len();
        let reviewed = pr.changes.files.iter().filter(|file| review.reviewed.contains(&file.path, &file.version)).count();
        let share = if total == 0 { 0.0 } else { reviewed as f32 / total as f32 };
        let url = pr.url.clone();
        let name = format!("PR {}", pr.number);
        let says = self.render_says();
        Some(
            div()
                .flex()
                .items_center()
                .gap_2()
                .flex_shrink_0()
                .flex_wrap()
                .min_h(px(36.0))
                .py(px(5.0))
                .px_2()
                .text_color(chrome::bar_text())
                .border_b_1()
                .border_color(chrome::divider())
                .child(div().flex_shrink_0().font_weight(FontWeight::BOLD).child(name.clone()))
                .child(match says {
                    Some(says) => div().flex_1().min_w(px(280.0)).child(says),
                    None => div()
                        .flex()
                        .flex_1()
                        .min_w(px(160.0))
                        .gap_2()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .child(div().min_w_0().truncate().child(title))
                        .children(into.map(|into| div().flex_shrink_0().text_color(chrome::hint_text()).child(into))),
                })
                .when(self.filter.is_active(), |header| header.child(self.filter_button(cx)))
                .child(
                    div()
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .w(px(80.0))
                                .h(px(6.0))
                                .rounded_full()
                                .bg(chrome::divider())
                                .child(div().h_full().rounded_full().w(gpui::relative(share)).bg(syntax_theme::added())),
                        )
                        .child(format!("{reviewed} of {}", count(total, "file"))),
                )
                .child(
                    chrome::button("pr-comments", format!("Comments {}", review.comments.open_count()))
                        .when(review.comments.shown, |button| button.text_color(chrome::accent()))
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(review) = &mut this.review {
                                review.comments.shown = !review.comments.shown;
                            }
                            cx.notify();
                        })),
                )
                .child(
                    chrome::button("history-pr-review", "Review with the agent")
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(HistoryEvent::WantsAgent { review: true, question: None }))),
                )
                .child(
                    chrome::button("history-agent", "Agent")
                        .on_click(|_, window, cx| window.dispatch_action(Box::new(crate::actions::ToggleAgentPanel), cx)),
                )
                .when_some(url, |bar, url| {
                    bar.child(chrome::button("history-pr-page", "Web page").on_click(cx.listener(
                        move |this, _, window, cx| {
                            this.choose(Op::OpenPage(name.clone(), url.clone()), window, cx);
                            cx.notify();
                        },
                    )))
                })
                .child(
                    chrome::button("history-refresh", "Refresh")
                        .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                )
                .child(
                    chrome::quiet_button("history-pr-close", "Close PR")
                        .on_click(cx.listener(|this, _, _, cx| this.leave_review(cx))),
                )
                .into_any_element(),
        )
    }

    /// Under the header: the files at the left, `text` (the diff) beside
    /// them. The line between them drags.
    pub(super) fn render_review_body(&mut self, text: AnyElement, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let cell = CellMetrics::measure(&self.font, window).width;
        let files = div()
            .w(px(self.files_width))
            // Beside an agent, the diff keeps most of the room.
            .max_w(gpui::relative(0.4))
            .flex_shrink_0()
            .h_full()
            .flex()
            .flex_col()
            .child(self.render_scope(cx))
            .when(self.focus == Focus::Commits, |column| column.child(self.render_commit_choice(cx)))
            .child(div().flex_1().min_h_0().child(self.render_review_files(cell, window, cx)));
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .on_drag_move(cx.listener(|this, event: &DragMoveEvent<FilesSplit>, _, cx| {
                let width = f32::from(event.event.position.x - event.bounds.origin.x);
                let most = (f32::from(event.bounds.size.width) * 0.4).max(140.0);
                this.files_width = width.clamp(140.0, most);
                cx.notify();
            }))
            .child(files)
            .child(split_handle("history-files-split", false, FilesSplit))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .children(self.render_file_bar(cx))
                    .child(div().flex().flex_1().min_h_0().child(text)),
            )
            .into_any_element()
    }

    /// What the diff has: all the changes, or one commit's. A click opens
    /// the commits, to choose.
    fn render_scope(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let open = self.focus == Focus::Commits;
        let (name, more) = match self.selected_commit().filter(|_| self.whole().is_none()) {
            Some(commit) => (commit.short_id().to_string(), commit.subject.clone()),
            None => ("All changes".to_string(), count(self.commits.len(), "commit")),
        };
        div().flex_shrink_0().p_2().child(
            div()
                .id("history-pr-scope")
                .flex()
                .items_center()
                .gap_2()
                .h(px(28.0))
                .px_2()
                .rounded_md()
                .bg(chrome::bar_background())
                .text_color(chrome::bar_text())
                .cursor_pointer()
                .hover(|row| row.bg(chrome::divider()))
                .child(div().flex_shrink_0().font_weight(FontWeight::BOLD).child(name))
                .child(div().flex_1().min_w_0().truncate().text_color(chrome::hint_text()).child(more))
                .child(if open { "▴" } else { "▾" })
                .on_click(cx.listener(|this, _, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    this.focus = if this.focus == Focus::Commits { Focus::Files } else { Focus::Commits };
                    cx.notify();
                })),
        )
    }

    /// The commits, and over them all the changes at once.
    fn render_commit_choice(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let height = self.font.row_height();
        let whole = self.whole().is_some();
        let shown = self.commits.len().clamp(1, 12) as f32;
        div()
            .flex_shrink_0()
            .pb_2()
            .border_b_1()
            .border_color(chrome::divider())
            .child(
                div()
                    .id("history-pr-all")
                    .h(height)
                    .line_height(height)
                    .px_2()
                    .cursor_pointer()
                    .when(whole, |row| row.bg(chrome::accent()).text_color(chrome::text_on_accent()))
                    .child("All changes")
                    .on_click(cx.listener(|this, _, window, cx| {
                        window.focus(&this.focus_handle, cx);
                        this.select_whole(cx);
                        this.focus = Focus::Files;
                        cx.notify();
                    })),
            )
            .child(
                div().h(height * shown).child(
                    uniform_list("history-commits", self.commits.len(), cx.processor(Self::render_commit_rows))
                        .track_scroll(&self.list_scroll)
                        .size_full(),
                ),
            )
    }

    /// The files under their folders, with what's been read of them.
    fn render_review_files(&self, cell: Pixels, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let mut list = div()
            .id("history-files")
            .flex()
            .flex_col()
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.files_scroll);
        let Some(details) = &self.details else { return list.into_any_element() };
        let focused = self.focus_handle.is_focused(window) && self.focus == Focus::Files;
        let columns = (self.files_width / f32::from(cell).max(1.0)) as usize;
        let mut folder = None;
        for (index, file) in details.files.iter().enumerate() {
            let (parent, name) = folder_and_name(&file.path);
            if folder != Some(parent) {
                folder = Some(parent);
                let parent = if parent.is_empty() { "Top folder" } else { parent };
                list = list.child(
                    div()
                        .flex_shrink_0()
                        .px_2()
                        .pt_1()
                        .whitespace_nowrap()
                        .text_color(chrome::hint_text())
                        .child(end_of(parent, columns.saturating_sub(3))),
                );
            }
            let lit = index == self.file && focused;
            let checked = self.is_reviewed(index);
            let comments = self.open_comments(&file.path);
            let plain = |color| if lit { chrome::text_on_accent() } else { color };
            let (added, removed) = match file.lines {
                Some((added, removed)) => (format!("+{added}"), format!("−{removed}")),
                None => (String::new(), String::new()),
            };
            list = list.child(
                self.file_row(index, focused, cx)
                    .flex_shrink_0()
                    .py(px(2.0))
                    .child(
                        div()
                            .id(("history-file-reviewed", index))
                            .flex_shrink_0()
                            .size(px(16.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_sm()
                            .border_1()
                            .border_color(plain(chrome::hint_text()))
                            .when(checked, |badge| {
                                badge
                                    .bg(syntax_theme::added())
                                    .text_color(chrome::window_background())
                                    .font_weight(FontWeight::BOLD)
                                    .child("✓")
                            })
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                window.focus(&this.focus_handle, cx);
                                this.focus = Focus::Files;
                                this.select_file(index, cx);
                                this.toggle_reviewed(index, cx);
                            })),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .when(checked && !lit, |name| name.text_color(chrome::hint_text()))
                            .when(file.status == 'D', |name| name.line_through())
                            .child(name.to_string()),
                    )
                    .when(comments > 0, |row| {
                        row.child(div().flex_shrink_0().text_color(plain(chrome::attention())).child(format!("● {comments}")))
                    })
                    .child(div().flex_shrink_0().text_color(plain(syntax_theme::added())).child(added))
                    .child(div().flex_shrink_0().text_color(plain(syntax_theme::removed())).child(removed)),
            );
        }
        list.into_any_element()
    }

    /// Scrolls the files so that `index` shows, with its folder's name.
    pub(super) fn show_file_row(&self, index: usize) {
        let (Some(_), Some(details)) = (&self.review, &self.details) else { return };
        let Some(files) = details.files.get(..=index) else { return };
        let mut folders = 0;
        let mut last = None;
        for file in files {
            let folder = folder_and_name(&file.path).0;
            if last != Some(folder) {
                last = Some(folder);
                folders += 1;
            }
        }
        self.files_scroll.scroll_to_item(if index == 0 { 0 } else { index + folders });
    }

    /// Over the diff: which file, and the button to go on.
    fn render_file_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let details = self.details.as_ref()?;
        let file = details.files.get(self.file)?;
        let name = match &file.old_path {
            Some(old) => format!("{old} → {}", file.path),
            None => file.path.clone(),
        };
        let next = if self.is_reviewed(self.file) {
            chrome::button("history-reviewed-next", "✓ Reviewed")
        } else {
            chrome::primary_button("history-reviewed-next", "Reviewed, next file")
        };
        let next = next.h(px(24.0)).on_click(cx.listener(|this, _, window, cx| {
            window.focus(&this.focus_handle, cx);
            if this.focus == Focus::Commits {
                this.focus = Focus::Files;
            }
            this.reviewed_next(cx);
            cx.notify();
        }));
        Some(
            div()
                .flex()
                .flex_shrink_0()
                .items_center()
                .gap_2()
                .h(px(34.0))
                .px_2()
                .bg(chrome::bar_background())
                .text_color(chrome::bar_text())
                .whitespace_nowrap()
                .child(div().flex_shrink_0().text_color(status_color(file.status)).child(file.status.to_string()))
                .child(div().min_w_0().truncate().font_weight(FontWeight::BOLD).child(name))
                .when_some(file.lines, |bar, (added, removed)| {
                    bar.child(div().flex_shrink_0().text_color(syntax_theme::added()).child(format!("+{added}")))
                        .child(div().flex_shrink_0().text_color(syntax_theme::removed()).child(format!("−{removed}")))
                })
                .child(div().flex_1())
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(chrome::hint_text())
                        .child(format!("{} of {}", self.file + 1, details.files.len())),
                )
                .child(next)
                .into_any_element(),
        )
    }
}

fn count(count: usize, what: &str) -> String {
    if count == 1 { format!("1 {what}") } else { format!("{count} {what}s") }
}

/// The folder of `path` (empty at the top), and the file's own name.
fn folder_and_name(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap_or(("", path))
}

/// The files folder by folder, as they're listed.
pub(super) fn sort_files(files: &mut [CommitFile]) {
    files.sort_by(|a, b| folder_and_name(&a.path).cmp(&folder_and_name(&b.path)));
}

/// `text`, or its last `columns` chars: a folder's end says more.
fn end_of(text: &str, columns: usize) -> String {
    let length = text.chars().count();
    if length <= columns {
        return text.to_string();
    }
    format!("…{}", text.chars().skip(length + 1 - columns.max(1)).collect::<String>())
}

/// The next file to read after `from`, going round.
fn next_unread(from: usize, count: usize, is_read: impl Fn(usize) -> bool) -> Option<usize> {
    (1..count).map(|step| (from + step) % count).find(|index| !is_read(*index))
}

/// The first line of the change after row `from` (`None`: from the start), or
/// before it. Comments between its lines don't split a change.
fn change_from(rows: &[text::TextRow], from: Option<usize>, forward: bool) -> Option<usize> {
    let mut starts = Vec::new();
    let mut inside = false;
    for (index, row) in rows.iter().enumerate().filter(|(_, row)| row.card.is_none()) {
        if row.is_change() && !inside {
            starts.push(index);
        }
        inside = row.is_change();
    }
    match (from, forward) {
        (None, true) => starts.first().copied(),
        (None, false) => None,
        (Some(from), true) => starts.into_iter().find(|start| *start > from),
        (Some(from), false) => starts.into_iter().rfind(|start| *start < from),
    }
}

/// The file of `details` that `path` names: from the repository, from `/`,
/// or only its end.
fn file_named(details: &CommitDetails, path: &str) -> Option<usize> {
    let path = path.trim_start_matches("./");
    let exact = details.files.iter().position(|file| file.path == path);
    exact.or_else(|| {
        let named = Path::new(path);
        details.files.iter().position(|file| {
            let file = Path::new(&file.path);
            file.ends_with(named) || (named.is_absolute() && named.ends_with(file)) || path.get(2..).is_some_and(|rest| (path.starts_with("a/") || path.starts_with("b/")) && file == Path::new(rest))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_listed_by_folder() {
        let file = |path: &str| CommitFile { status: 'M', path: path.into(), old_path: None, version: String::new(), lines: None };
        let mut files = ["a/b.rs", "a/c/x.rs", "a/d.rs", "z.md"].map(file);
        sort_files(&mut files);
        assert_eq!(files.each_ref().map(|file| file.path.as_str()), ["z.md", "a/b.rs", "a/d.rs", "a/c/x.rs"]);
        assert_eq!(end_of("crates/next-term/src", 9), "…term/src");
        assert_eq!(end_of("src", 9), "src");
    }

    #[test]
    fn the_next_file_is_one_not_read_yet() {
        let read = [true, false, true, false];
        assert_eq!(next_unread(1, 4, |index| read[index]), Some(3));
        assert_eq!(next_unread(3, 4, |index| read[index]), Some(1), "going round");
        assert_eq!(next_unread(0, 1, |_| false), None);
        assert_eq!(next_unread(0, 3, |_| true), None);
    }

    #[test]
    fn changes_are_found_from_a_line() {
        let row = |style| text::TextRow { line: Some(1), ..text::TextRow::new("", "x", style) };
        let mut rows = [TextStyle::Plain, TextStyle::Removed, TextStyle::Added, TextStyle::Added, TextStyle::Plain, TextStyle::Added].map(row);
        // A comment in the middle of the first one.
        rows[2] = text::TextRow { line: None, card: Some(text::Card { comment: Some(0), part: text::CardPart::Body }), ..rows[2].clone() };
        assert_eq!(change_from(&rows, None, true), Some(1));
        assert_eq!(change_from(&rows, Some(1), true), Some(5));
        assert_eq!(change_from(&rows, Some(5), true), None);
        assert_eq!(change_from(&rows, Some(5), false), Some(1));
        assert_eq!(change_from(&rows, Some(3), false), Some(1), "back to the start of this one");
        assert_eq!(change_from(&rows, Some(1), false), None);
    }

    #[test]
    fn an_agents_file_is_found_among_the_changed_ones() {
        let file = |path: &str| CommitFile { status: 'M', path: path.into(), old_path: None, version: "100644:abc".into(), lines: None };
        let details = CommitDetails {
            id: "a".into(),
            parents: Vec::new(),
            author: String::new(),
            email: String::new(),
            author_time: 0,
            author_date: String::new(),
            committer: String::new(),
            commit_time: 0,
            commit_date: String::new(),
            message: String::new(),
            files: vec![file("src/ui/main.rs"), file("main.rs"), file("docs/a.md")],
        };
        let found = |path| file_named(&details, path);
        assert_eq!(found("main.rs"), Some(1), "exactly that one first");
        assert_eq!(found("./src/ui/main.rs"), Some(0));
        assert_eq!(found("ui/main.rs"), Some(0));
        assert_eq!(found("/home/me/project/docs/a.md"), Some(2));
        assert_eq!(found("b/docs/a.md"), Some(2));
        assert_eq!(found("other.rs"), None);
        assert_eq!(found("in.rs"), None);
    }
}
