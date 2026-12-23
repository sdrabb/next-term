//! The History view's right-click menu, and what its entries do: copy
//! text, open files, and git commands on the commit (check out, branch,
//! tag, cherry-pick, revert, merge, rebase, reset, delete a branch or
//! tag).
//!
//! Commands that change the repository ask first (a question at the top:
//! `y` or Enter is yes); a branch or tag needs a name (typed at the top).
//! Git runs on a background thread; afterwards the history reloads.

use std::path::PathBuf;

use gpui::{ClipboardItem, Context, Pixels, Point, Window};
use nt_session::review_comments::Anchor;
use nt_git::{Commit, CommitFile, RefKind, Repository, ResetMode};

use crate::line_input::LineInput;
use super::{HistoryEvent, HistoryView};

/// What a menu entry does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Op {
    /// Put this text on the clipboard (the label says what it is).
    Copy(String, &'static str),
    CopySelection,
    AddComment(Box<Anchor>),
    /// Ask the AI agent about what's selected or shown.
    Ask,
    OpenFile(PathBuf),
    /// Open this page in the browser (what it is, its address).
    OpenPage(String, String),
    /// Show only this path's history (relative to the repository).
    FileHistory(String),
    /// Set the filter line to this.
    Filter(String),
    /// Show this pull request (0: ask which).
    Review(u64),
    Checkout(String),
    /// Ask for a name, then create a branch at the commit (and check it
    /// out if `switch`).
    NewBranch { commit: String, switch: bool },
    NewTag(String),
    CherryPick(String),
    Revert { commit: String, merge: bool },
    Merge(String),
    Rebase(String),
    Reset { commit: String, mode: ResetMode },
    DeleteBranch(String),
    DeleteTag(String),
}

/// One entry: a separator when `op` is `None`.
pub(super) struct MenuItem {
    pub label: String,
    pub op: Option<Op>,
    /// Throws work away: shown in the warning colour.
    pub danger: bool,
}

impl MenuItem {
    fn new(label: impl Into<String>, op: Op) -> Self {
        Self { label: label.into(), op: Some(op), danger: false }
    }

    fn danger(label: impl Into<String>, op: Op) -> Self {
        Self { label: label.into(), op: Some(op), danger: true }
    }

    fn separator() -> Self {
        Self { label: String::new(), op: None, danger: false }
    }
}

/// The open menu.
pub(super) struct Menu {
    /// Where it opens, in window coordinates.
    pub position: Point<Pixels>,
    pub items: Vec<MenuItem>,
    /// The entry the keys are on.
    pub selected: usize,
}

/// A command waiting for a yes.
pub(super) struct Question {
    pub text: String,
    pub op: Op,
}

/// A name being typed for a new branch or tag.
pub(super) struct Prompt {
    pub label: &'static str,
    pub text: LineInput,
    pub op: Op,
}

/// The menu for a commit. `branch` is the branch checked out;
/// `pull_request` is the one it merged, if any (number, web page).
pub(super) fn commit_menu(commit: &Commit, branch: &str, pull_request: Option<(u64, String)>) -> Vec<MenuItem> {
    let short = commit.short_id().to_string();
    let id = commit.id.clone();
    let mut items = vec![
        MenuItem::new("Copy commit id", Op::Copy(id.clone(), "commit id")),
        MenuItem::new("Copy short id", Op::Copy(short.clone(), "short id")),
        MenuItem::new("Copy message", Op::Copy(commit.subject.clone(), "message")),
        MenuItem::separator(),
        MenuItem::new(
            format!("Only commits by {}", commit.author),
            Op::Filter(format!("author:\"{}\"", regex_escape(&commit.author))),
        ),
    ];
    if let Some((number, url)) = pull_request {
        let name = format!("PR {number}");
        items.push(MenuItem::new(format!("Review {name} here"), Op::Review(number)));
        items.push(MenuItem::new(format!("Open {name} in the browser"), Op::OpenPage(name, url.clone())));
        items.push(MenuItem::new(format!("Copy the link to PR {number}"), Op::Copy(url, "link")));
    }
    items.push(MenuItem::new("Ask the AI agent…", Op::Ask));
    items.push(MenuItem::separator());

    // Checking out: its branches, remote branches (as local ones), the
    // commit itself.
    for label in &commit.refs {
        match label.kind {
            RefKind::Branch => items.push(MenuItem::new(
                format!("Check out branch {}", label.name),
                Op::Checkout(label.name.clone()),
            )),
            RefKind::Remote => {
                let local = label.name.split_once('/').map_or(label.name.as_str(), |(_, b)| b);
                items.push(MenuItem::new(
                    format!("Check out {local} (tracking {})", label.name),
                    Op::Checkout(local.to_string()),
                ));
            }
            _ => {}
        }
    }
    items.push(MenuItem::new(
        format!("Check out {short} (detached)"),
        Op::Checkout(id.clone()),
    ));
    items.push(MenuItem::new(
        "Create branch here…",
        Op::NewBranch { commit: id.clone(), switch: false },
    ));
    items.push(MenuItem::new(
        "Create branch here and check it out…",
        Op::NewBranch { commit: id.clone(), switch: true },
    ));
    items.push(MenuItem::new("Create tag here…", Op::NewTag(id.clone())));
    items.push(MenuItem::separator());

    // Bringing it into the current branch. A branch name reads better
    // than an id for merge and rebase.
    let target = commit
        .refs
        .iter()
        .find(|label| matches!(label.kind, RefKind::Branch | RefKind::Remote))
        .map_or(short.clone(), |label| label.name.clone());
    let merge_target = commit
        .refs
        .iter()
        .find(|label| matches!(label.kind, RefKind::Branch | RefKind::Remote))
        .map_or(id.clone(), |label| label.name.clone());
    items.push(MenuItem::new(
        format!("Cherry-pick onto {branch}"),
        Op::CherryPick(id.clone()),
    ));
    items.push(MenuItem::new(
        format!("Revert {short} on {branch}"),
        Op::Revert { commit: id.clone(), merge: commit.parents.len() > 1 },
    ));
    items.push(MenuItem::new(
        format!("Merge {target} into {branch}"),
        Op::Merge(merge_target.clone()),
    ));
    items.push(MenuItem::new(
        format!("Rebase {branch} onto {target}"),
        Op::Rebase(merge_target),
    ));
    items.push(MenuItem::separator());
    items.push(MenuItem::new(
        format!("Reset {branch} here (soft: keep changes staged)"),
        Op::Reset { commit: id.clone(), mode: ResetMode::Soft },
    ));
    items.push(MenuItem::new(
        format!("Reset {branch} here (mixed: keep changes)"),
        Op::Reset { commit: id.clone(), mode: ResetMode::Mixed },
    ));
    items.push(MenuItem::danger(
        format!("Reset {branch} here (hard: discard changes)"),
        Op::Reset { commit: id, mode: ResetMode::Hard },
    ));

    let deletable: Vec<_> = commit
        .refs
        .iter()
        .filter(|label| matches!(label.kind, RefKind::Branch | RefKind::Tag))
        .collect();
    if !deletable.is_empty() {
        items.push(MenuItem::separator());
        for label in deletable {
            items.push(match label.kind {
                RefKind::Tag => MenuItem::danger(
                    format!("Delete tag {}", label.name),
                    Op::DeleteTag(label.name.clone()),
                ),
                _ => MenuItem::danger(
                    format!("Delete branch {}", label.name),
                    Op::DeleteBranch(label.name.clone()),
                ),
            });
        }
    }
    items
}

/// The menu for a file of the commit.
pub(super) fn file_menu(file: &CommitFile, root: &std::path::Path) -> Vec<MenuItem> {
    let mut items = Vec::new();
    let path = root.join(&file.path);
    if path.is_file() {
        items.push(MenuItem::new("Open file", Op::OpenFile(path.clone())));
    }
    items.push(MenuItem::new("History of this file", Op::FileHistory(file.path.clone())));
    items.push(MenuItem::separator());
    items.push(MenuItem::new("Copy path", Op::Copy(file.path.clone(), "path")));
    items.push(MenuItem::new(
        "Copy full path",
        Op::Copy(path.display().to_string(), "full path"),
    ));
    items
}

/// The menu for the text panel.
pub(super) fn text_menu(has_selection: bool, commit: Option<&Commit>, anchor: Option<Anchor>) -> Vec<MenuItem> {
    let mut items = vec![MenuItem::new("Ask the AI agent…", Op::Ask)];
    if let Some(anchor) = anchor {
        items.insert(0, MenuItem::new("Add review comment…", Op::AddComment(Box::new(anchor))));
    }
    if has_selection {
        items.push(MenuItem::new("Copy", Op::CopySelection));
    }
    if let Some(commit) = commit {
        items.push(MenuItem::new("Copy commit id", Op::Copy(commit.id.clone(), "commit id")));
        items.push(MenuItem::new("Copy message", Op::Copy(commit.subject.clone(), "message")));
    }
    items
}

impl HistoryView {
    /// Opens a menu at `position`.
    pub(super) fn open_menu(&mut self, items: Vec<MenuItem>, position: Point<Pixels>, cx: &mut Context<Self>) {
        if items.is_empty() {
            return;
        }
        let selected = items.iter().position(|item| item.op.is_some()).unwrap_or(0);
        self.menu = Some(Menu { position, items, selected });
        cx.notify();
    }

    /// Moves the menu's highlight to the next (or previous) entry.
    pub(super) fn move_in_menu(&mut self, forward: bool) {
        let Some(menu) = &mut self.menu else { return };
        let count = menu.items.len();
        let mut index = menu.selected;
        for _ in 0..count {
            index = if forward { (index + 1) % count } else { (index + count - 1) % count };
            if menu.items[index].op.is_some() {
                menu.selected = index;
                return;
            }
        }
    }

    /// Runs menu entry `index` and closes the menu.
    pub(super) fn pick(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let op = self
            .menu
            .take()
            .and_then(|menu| menu.items.into_iter().nth(index))
            .and_then(|item| item.op);
        if let Some(op) = op {
            self.choose(op, window, cx);
        }
        cx.notify();
    }

    /// Does `op`, or asks first (a question or a name) if it changes the
    /// repository.
    pub(super) fn choose(&mut self, op: Op, window: &mut Window, cx: &mut Context<Self>) {
        let branch = self.current_branch.clone();
        let short = |id: &str| id[..id.len().min(8)].to_string();
        let question = match &op {
            Op::AddComment(anchor) => return self.compose_comment((**anchor).clone(), None, window, cx),
            Op::Copy(text, what) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                self.message = Some((format!("Copied the {what}"), false));
                return;
            }
            Op::CopySelection => {
                self.copy_selection(cx);
                return;
            }
            Op::OpenFile(path) => {
                cx.emit(HistoryEvent::OpenFile(path.clone()));
                return;
            }
            Op::OpenPage(what, url) => {
                crate::editor_view::open_in_browser(url);
                self.message = Some((format!("Opened {what} in the browser"), false));
                return;
            }
            Op::Ask => {
                cx.emit(HistoryEvent::WantsAgent { review: false, question: None });
                return;
            }
            Op::Review(0) => return self.choose_pull_request(cx),
            Op::Review(number) => return self.review(*number, None, cx),
            Op::Filter(text) => {
                self.apply_filter(text, cx);
                return;
            }
            Op::FileHistory(path) => {
                self.path = Some(path.clone());
                self.limit = super::PAGE;
                self.reload(cx);
                return;
            }
            Op::NewBranch { switch, .. } => {
                let label = if *switch { "New branch (checked out)" } else { "New branch" };
                self.prompt = Some(Prompt { label, text: LineInput::default(), op });
                return;
            }
            Op::NewTag(_) => {
                self.prompt = Some(Prompt { label: "New tag", text: LineInput::default(), op });
                return;
            }
            // Checking out is easy to undo, and git refuses if it would
            // lose changes: no question.
            Op::Checkout(_) => return self.run_git(op, cx),
            Op::CherryPick(id) => format!("Cherry-pick {} onto {branch}?", short(id)),
            Op::Revert { commit, .. } => format!("Add a commit on {branch} undoing {}?", short(commit)),
            Op::Merge(target) => format!("Merge {} into {branch}?", short_ref(target)),
            Op::Rebase(target) => format!("Rebase {branch} onto {}?", short_ref(target)),
            Op::Reset { commit, mode } => match mode {
                ResetMode::Hard => format!(
                    "Reset {branch} to {} and DISCARD all uncommitted changes?",
                    short(commit)
                ),
                ResetMode::Mixed => format!("Reset {branch} to {} (keeping the changes)?", short(commit)),
                ResetMode::Soft => format!("Reset {branch} to {} (keeping the changes staged)?", short(commit)),
            },
            Op::DeleteBranch(name) => format!("Delete branch {name}?"),
            Op::DeleteTag(name) => format!("Delete tag {name}?"),
        };
        self.question = Some(Question { text: question, op });
    }

    /// Answers the question: yes runs its command.
    pub(super) fn answer(&mut self, yes: bool, cx: &mut Context<Self>) {
        if let Some(question) = self.question.take()
            && yes
        {
            self.run_git(question.op, cx);
        }
        cx.notify();
    }

    /// Enter on the name prompt: runs its command with the name.
    pub(super) fn submit_prompt(&mut self, cx: &mut Context<Self>) {
        let Some(prompt) = self.prompt.take() else { return };
        let name = prompt.text.text().trim().to_string();
        let op = match prompt.op {
            Op::Review(_) => return self.submit_pull_request(&name, cx),
            Op::NewBranch { commit, switch } => GitWithName::Branch { commit, switch, name },
            Op::NewTag(commit) => GitWithName::Tag { commit, name },
            _ => return,
        };
        self.run(
            move |repo| match op {
                GitWithName::Branch { commit, switch, name } => {
                    repo.create_branch(&name, &commit, switch).map(|_| format!("Created branch {name}"))
                }
                GitWithName::Tag { commit, name } => {
                    repo.create_tag(&name, &commit).map(|_| format!("Created tag {name}"))
                }
            },
            cx,
        );
    }

    /// Runs a git command of the menu.
    fn run_git(&mut self, op: Op, cx: &mut Context<Self>) {
        self.run(
            move |repo| match op {
                Op::Checkout(target) => repo.checkout(&target),
                Op::CherryPick(id) => repo.cherry_pick(&id),
                Op::Revert { commit, merge } => repo.revert(&commit, merge),
                Op::Merge(target) => repo.merge(&target),
                Op::Rebase(target) => repo.rebase(&target),
                Op::Reset { commit, mode } => repo.reset(&commit, mode),
                Op::DeleteBranch(name) => repo.delete_branch(&name, false),
                Op::DeleteTag(name) => repo.delete_tag(&name),
                _ => Ok(String::new()),
            },
            cx,
        );
    }

    /// `U`, or the button: fetches every remote. What came is said, and is
    /// in the list if all branches are shown.
    pub(super) fn fetch_all(&mut self, cx: &mut Context<Self>) {
        if self.repo.is_none() || self.git_task.is_some() {
            return;
        }
        self.run(|repo| repo.fetch_all(), cx);
        self.fetching = true;
        self.message = Some(("Fetching all remotes…".into(), false));
    }

    /// Runs `command` on a background thread, shows its result, reloads.
    fn run(
        &mut self,
        command: impl FnOnce(&Repository) -> anyhow::Result<String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(repo) = self.repo.clone() else { return };
        self.fetching = false;
        self.message = Some(("Running git…".into(), false));
        let work = cx.background_executor().spawn(async move { command(&repo) });
        self.git_task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.git_task = None;
                this.fetching = false;
                this.keep_error = result.is_err();
                this.message = Some(match result {
                    Ok(text) if text.is_empty() => ("Done".into(), false),
                    Ok(text) => (text, false),
                    Err(error) => (format!("{error:#}"), true),
                });
                // The commit list keeps the selection on the same commit.
                this.reload(cx);
            });
        }));
        cx.notify();
    }
}

/// A command that needs the typed name.
enum GitWithName {
    Branch { commit: String, switch: bool, name: String },
    Tag { commit: String, name: String },
}

/// `text` with regular expression characters escaped (names are matched
/// as regular expressions by `git log --author`).
fn regex_escape(text: &str) -> String {
    let mut escaped = String::new();
    for c in text.chars() {
        if ".*+?()[]{}|^$\\".contains(c) {
            escaped.push('\\');
        }
        escaped.push(c);
    }
    escaped
}

/// A branch name as is, a commit id shortened.
fn short_ref(target: &str) -> String {
    let is_id = target.len() == 40 && target.chars().all(|c| c.is_ascii_hexdigit());
    if is_id { target[..8].to_string() } else { target.to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nt_git::RefLabel;

    #[test]
    fn commit_menu_offers_its_branches() {
        let commit = Commit {
            id: "a".repeat(40),
            parents: vec!["b".repeat(40)],
            refs: vec![
                RefLabel { kind: RefKind::Branch, name: "feature".into() },
                RefLabel { kind: RefKind::Remote, name: "origin/feature".into() },
                RefLabel { kind: RefKind::Tag, name: "v1".into() },
            ],
            author: "A".into(),
            email: String::new(),
            time: 0,
            subject: "Do it".into(),
        };
        let url = "https://github.com/a/b/pull/12".to_string();
        let with_pr = commit_menu(&commit, "main", Some((12, url.clone())));
        assert!(with_pr.iter().any(|item| {
            item.label == "Open PR 12 in the browser" && item.op == Some(Op::OpenPage("PR 12".into(), url.clone()))
        }));
        let items = commit_menu(&commit, "main", None);
        assert!(!items.iter().any(|item| item.label.contains("PR")));
        let labels: Vec<_> = items.iter().map(|item| item.label.as_str()).collect();
        assert!(labels.contains(&"Check out branch feature"));
        assert!(labels.contains(&"Check out feature (tracking origin/feature)"));
        assert!(labels.contains(&"Merge feature into main"));
        assert!(labels.contains(&"Delete branch feature"));
        assert!(labels.contains(&"Delete tag v1"));
        assert!(items.iter().any(|item| item.op == Some(Op::Checkout("feature".into()))));
        assert!(labels.contains(&"Only commits by A"));
        assert_eq!(regex_escape("J. Doe (x)"), r"J\. Doe \(x\)");
        assert_eq!(short_ref(&"c".repeat(40)), "cccccccc");
        assert_eq!(short_ref("origin/main"), "origin/main");
    }
}
