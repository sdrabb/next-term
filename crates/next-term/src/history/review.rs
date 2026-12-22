//! Reviewing a pull request in the History view, and asking an AI agent
//! about what's shown.
//!
//! `p` (or "Review PR…") takes a number, or the pull request's web page,
//! and fetches it (see `nt_git::pull_request`; no branch is made). The list
//! then has its commits only, under a bar for all its changes at once.
//!
//! Ctrl+Shift+L opens a box to ask the agent about the selected lines, or
//! about the commit or pull request shown. The workspace passes the
//! question on, and shows the agent beside the history (see
//! `workspace/agent.rs`). Ctrl+click on a place in its answer shows it here.

use std::path::Path;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Context, Entity, Focusable as _, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, ScrollStrategy, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px,
};
use nt_git::{CommitDetails, PullRequest, parse_pull_request};

use super::menu::{Op, Prompt};
use super::text::{self, TextStyle};
use super::{Focus, HistoryEvent, HistoryView, PAGE};
use crate::editor_view::ask_card;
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
    target: Option<String>,
    /// All its changes are shown, not one commit's.
    pub whole: bool,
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
        let Some(repo) = self.repo.clone().filter(|_| self.git_task.is_none()) else { return };
        self.message = Some((format!("Fetching PR {number}…"), false));
        let folder = self.folder.clone();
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
                    Ok(pr) => {
                        this.message = None;
                        this.path = None;
                        this.search = None;
                        this.filter = Default::default();
                        this.filter_text.clear();
                        this.limit = PAGE;
                        this.focus = Focus::Commits;
                        this.review = Some(Review { pr, target, whole: true });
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
        self.review = None;
        self.limit = PAGE;
        self.reload(cx);
    }

    /// Shows all the pull request's changes.
    pub(super) fn select_whole(&mut self, cx: &mut Context<Self>) {
        if let Some(review) = self.review.as_mut().filter(|review| !review.whole) {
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
        let rows = &self.text.get(start.0..=last)?;
        let lines: Vec<String> = rows.iter().map(text::TextRow::as_diff).collect();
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

    /// Opens the box to ask `agent`; for a `review`, with what to ask for.
    /// Returns false if nothing's shown to ask about.
    pub fn open_ask(&mut self, agent: String, review: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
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
        if review && input.read(cx).text().trim().is_empty() {
            input.update(cx, |input, cx| input.set_text(REVIEW, cx));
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

    /// The bar over the pull request's commits: all its changes at once,
    /// and what to do with it.
    pub(super) fn render_review(&self, focused: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let review = self.review.as_ref()?;
        let pr = &review.pr;
        let count = |count: usize, what: &str| if count == 1 { format!("1 {what}") } else { format!("{count} {what}s") };
        let into = pr.target.as_ref().map(|target| format!("into {target} · ")).unwrap_or_default();
        let says = format!("{into}{} · {}", count(self.commits.len(), "commit"), count(pr.changes.files.len(), "file"));
        let lit = review.whole && focused && self.focus == Focus::Commits;
        let url = pr.url.clone();
        let name = format!("PR {}", pr.number);
        Some(
            div()
                .flex()
                .flex_shrink_0()
                .items_center()
                .gap_2()
                .px_2()
                .pb_1()
                .child(
                    div()
                        .id("history-pr-all")
                        .flex()
                        .flex_1()
                        .min_w_0()
                        .items_center()
                        .gap_2()
                        .h(px(26.0))
                        .px_2()
                        .rounded_md()
                        .cursor_pointer()
                        .when(review.whole, |row| row.bg(syntax_theme::current_line()))
                        .when(lit, |row| row.bg(chrome::accent()).text_color(chrome::text_on_accent()))
                        .child(div().flex_shrink_0().font_weight(FontWeight::BOLD).child(name.clone()))
                        .child(div().flex_shrink_0().child("All changes"))
                        .child(div().min_w_0().truncate().when(!lit, |says| says.text_color(chrome::hint_text())).child(says))
                        .on_click(cx.listener(|this, _, window, cx| {
                            window.focus(&this.focus_handle, cx);
                            this.focus = Focus::Commits;
                            this.select_whole(cx);
                            cx.notify();
                        })),
                )
                .child(
                    chrome::primary_button("history-pr-review", "Review with the agent")
                        .flex_shrink_0()
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(HistoryEvent::WantsAgent { review: true }))),
                )
                .when_some(url, |bar, url| {
                    bar.child(chrome::button("history-pr-page", "Web page").flex_shrink_0().on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.choose(Op::OpenPage(name.clone(), url.clone()), cx);
                            cx.notify();
                        },
                    )))
                })
                .child(
                    chrome::button("history-pr-close", "Close PR")
                        .flex_shrink_0()
                        .on_click(cx.listener(|this, _, _, cx| this.leave_review(cx))),
                )
                .into_any_element(),
        )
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
    use nt_git::CommitFile;

    #[test]
    fn an_agents_file_is_found_among_the_changed_ones() {
        let file = |path: &str| CommitFile { status: 'M', path: path.into(), old_path: None };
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
