//! Asking an AI agent about part of a file, without leaving it: with some
//! lines selected, Ctrl+Shift+L (`SPC a a`, the editor's right-click menu)
//! opens a box to type the question in; the lines and the question then go
//! to the agent beside the code (see `agent_panel.rs`).
//!
//! The agent gets where the lines are (`src/main.rs:10-20`) and the text
//! itself, so it works with any agent and with unsaved changes. They're
//! pasted in its prompt as a person would.
//!
//! Only terminals running a known agent (settings: `[[agents]]`) are
//! candidates, and only once the agent takes pastes as such: anywhere
//! else, every line would be run as a command.
//!
//! The other way round, Ctrl+click on a file's name in an agent's answer
//! opens it.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui::{App, Context, Entity, Window};
use nt_syntax::FileRef;
use nt_workspace::{PaneId, ViewKind};

use super::{PaneView, Workspace};
use crate::actions::SendToAgent;
use crate::editor_view::EditorView;
use crate::history::HistoryView;
use crate::picker::PickTarget;
use crate::toast::Toast;

/// Above this many bytes only the place is sent: the agent can read the
/// lines itself, and a prompt has limits.
const MAX_TEXT: usize = 50_000;

/// Part of a file, for an agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Excerpt {
    /// First and last line, from 1.
    pub first: usize,
    pub last: usize,
    pub text: String,
    /// The file has unsaved changes, so it may differ on disk.
    pub modified: bool,
}

impl Excerpt {
    fn is_too_long(&self) -> bool {
        self.text.len() > MAX_TEXT
    }

    /// "line 3" or "lines 3 to 9".
    pub fn lines(&self) -> String {
        if self.first == self.last {
            format!("line {}", self.first)
        } else {
            format!("lines {} to {}", self.first, self.last)
        }
    }

    /// What goes in the prompt, for a file the agent knows as `path`.
    fn prompt(&self, path: &Path) -> String {
        let mut prompt = format!("{}:{}", path.display(), self.first);
        if self.last != self.first {
            prompt += &format!("-{}", self.last);
        }
        if self.modified {
            prompt += " (with unsaved changes)";
        }
        prompt.push('\n');
        if self.is_too_long() {
            return prompt;
        }
        let language = path.extension().map(|extension| extension.to_string_lossy()).unwrap_or_default();
        prompt + &fenced(&self.text, &language)
    }
}

/// `text` without control characters: pasted in a terminal (a log's
/// colours, say), they would act as keys.
pub fn printable(text: &str) -> String {
    text.replace("\r\n", "\n").chars().filter(|ch| !ch.is_control() || matches!(ch, '\n' | '\t')).collect()
}

/// `text` for a prompt, as a block of code. If it's too long, only its
/// start.
pub fn fenced(text: &str, language: &str) -> String {
    let mut text = printable(text);
    if text.len() > MAX_TEXT {
        let end = text[..text.floor_char_boundary(MAX_TEXT)].rfind('\n').unwrap_or(0);
        text.truncate(end);
        text += "\n[…]";
    }
    // The fence must be longer than any run of ` in the text.
    let longest = text.split(|ch| ch != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest.max(2) + 1);
    format!("{fence}{language}\n{}\n{fence}\n", text.trim_end_matches('\n'))
}

/// The view a question was typed in.
enum Asker {
    Editor(Entity<EditorView>),
    History(Entity<HistoryView>),
}

impl Asker {
    fn set_asking(&self, asking: bool, cx: &mut App) {
        match self {
            Asker::Editor(editor) => editor.update(cx, |editor, cx| editor.set_asking(asking, cx)),
            Asker::History(history) => history.update(cx, |history, cx| history.set_asking(asking, cx)),
        }
    }

    fn close(&self, window: &mut Window, cx: &mut App) {
        match self {
            Asker::Editor(editor) => editor.update(cx, |editor, cx| editor.close_ask(window, cx)),
            Asker::History(history) => history.update(cx, |history, cx| history.close_ask(window, cx)),
        }
    }
}

/// How long an agent gets to show a pasted text in its prompt.
const ECHO_TIME: Duration = Duration::from_millis(2500);
const ECHO_STEP: Duration = Duration::from_millis(80);

/// The letters and digits of `text`: what's left of it on a screen that
/// wraps and frames it in its own way.
fn plain(text: &str) -> String {
    text.chars().filter(|ch| ch.is_alphanumeric()).collect()
}

/// Whether a prompt took a text that was pasted: `screen` shows its end, or
/// a note like "[Pasted text #1 +8 lines]", once more than `before` did.
fn took_paste(before: &str, screen: &str, text: &str) -> bool {
    let text = plain(text);
    let end: String = text.chars().skip(text.chars().count().saturating_sub(16)).collect();
    let more = |what: &str| !what.is_empty() && screen.matches(what).count() > before.matches(what).count();
    more(&end) || more("Pastedtext") || more("Pastedcontent")
}

impl Workspace {
    /// Ctrl+Shift+L / `SPC a a`: opens a box under the selected lines to
    /// ask the agent about them.
    pub(super) fn send_to_agent(&mut self, _: &SendToAgent, window: &mut Window, cx: &mut Context<Self>) {
        if self.showing_history {
            return self.ask_about_history(false, window, cx);
        }
        let editor = self.views.focused_pane().and_then(|id| self.editor(id)).filter(|_| !self.in_full_view());
        let Some(editor) = editor else {
            return self.show_toast(Toast::failed("Select some lines of a file in Code first"), cx);
        };
        let Some(agent) = self.agent_to_ask(cx).and_then(|pane| self.agent_name(pane, cx)) else {
            // The panel offers to start one.
            self.agent_panel.shown = true;
            self.find_agents(cx);
            return self.show_toast(Toast::failed("No AI agent is running: start one, then ask it"), cx);
        };
        if !editor.update(cx, |editor, cx| editor.open_ask(agent, window, cx)) {
            self.show_toast(Toast::failed("No lines to ask about"), cx);
        }
    }

    /// Opens the box in the History view: about the selected lines, or the
    /// commit or pull request shown (`review`: with what to ask for).
    pub(super) fn ask_about_history(&mut self, review: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(agent) = self.agent_to_ask(cx).and_then(|pane| self.agent_name(pane, cx)) else {
            self.agent_panel.shown = true;
            self.find_agents(cx);
            return self.show_toast(Toast::failed("No AI agent is running: start one, then ask it"), cx);
        };
        if !self.history.update(cx, |history, cx| history.open_ask(agent, review, window, cx)) {
            self.show_toast(Toast::failed("There's no commit to ask about"), cx);
        }
    }

    /// Asks the agent `question` about what the History view shows, in the
    /// repository at `root`.
    pub(super) fn ask_from_history(&mut self, about: String, root: PathBuf, question: String, window: &mut Window, cx: &mut Context<Self>) {
        let asker = Asker::History(self.history.clone());
        let prompt = |folder: Option<&Path>| match folder {
            Some(folder) if folder.starts_with(&root) => about,
            // Its git commands would run elsewhere.
            _ => format!("In the repository {}:\n{about}", root.display()),
        };
        self.send_question(asker, prompt, question, window, cx);
    }

    /// The agent questions go to: the one beside the code, else the one
    /// last used.
    fn agent_to_ask(&self, cx: &App) -> Option<PaneId> {
        let mut panes = self.agent_panes(cx);
        if self.showing_history {
            // Those the panel can show: a split of the Code view isn't seen.
            panes.retain(|pane| self.views.view_of(*pane) == Some(ViewKind::Terminals));
        }
        self.panel_agent().filter(|pane| self.runs_agent(*pane, cx)).or(panes.first().copied())
    }

    /// Asks the agent `question` about `excerpt` of the file in `editor`.
    pub(super) fn ask_agent(
        &mut self,
        editor: Entity<EditorView>,
        excerpt: Excerpt,
        question: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let file = editor.read(cx).path().to_path_buf();
        // As the agent sees it: from its own folder, if it's in there.
        let prompt = |folder: Option<&Path>| excerpt.prompt(folder.and_then(|folder| file.strip_prefix(folder).ok()).unwrap_or(&file));
        self.send_question(Asker::Editor(editor), prompt, question, window, cx);
    }

    /// Pastes what a question is about, then the question, in the agent's
    /// prompt. `prompt` writes the first for an agent in that folder.
    ///
    /// Enter is only pressed once the agent shows the question in its
    /// prompt. When it's asking for a permission instead, text isn't taken,
    /// and Enter would say yes to something nobody read.
    fn send_question(
        &mut self,
        asker: Asker,
        prompt: impl FnOnce(Option<&Path>) -> String,
        question: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pane) = self.agent_to_ask(cx) else {
            return self.show_toast(Toast::failed("The agent isn't running any more"), cx);
        };
        let Some(PaneView::Terminal(terminal)) = self.panes.get(&pane).map(|pane| pane.view.clone()) else { return };
        // Beside the code, unless it's already there in a split.
        if self.views.view_of(pane) == Some(ViewKind::Terminals) {
            self.show_agent(pane, cx);
        }
        if self.waiting.iter().any(|waiting| waiting.pane == pane) {
            self.focus_panel(window, cx);
            return self.show_toast(Toast::failed("The agent is waiting for your answer: that first"), cx);
        }
        if !terminal.read(cx).accepts_paste() {
            return self.show_toast(Toast::failed("The agent isn't ready for text yet"), cx);
        }
        let mut texts = vec![prompt(terminal.read(cx).working_directory().as_deref())];
        if !question.is_empty() {
            texts.push(question.clone());
        }
        asker.set_asking(true, cx);

        cx.spawn_in(window, async move |this, cx| {
            let mut taken = true;
            for text in texts {
                let before = terminal.read_with(cx, |terminal, _| plain(&terminal.screen_text()));
                terminal.read_with(cx, |terminal, _| terminal.paste_text(&text));
                taken = false;
                let start = Instant::now();
                while !taken && start.elapsed() < ECHO_TIME {
                    cx.background_executor().timer(ECHO_STEP).await;
                    let screen = terminal.read_with(cx, |terminal, _| plain(&terminal.screen_text()));
                    taken = took_paste(&before, &screen, &text);
                }
                if !taken {
                    break;
                }
            }
            let _ = this.update_in(cx, |this, window, cx| {
                if !taken {
                    // The box stays, with the question.
                    asker.set_asking(false, cx);
                    this.focus_panel(window, cx);
                    return this.show_toast(Toast::failed("Not asked: the agent is busy with something else"), cx);
                }
                asker.close(window, cx);
                if question.is_empty() {
                    // Only the lines: the question is typed there.
                    this.focus_panel(window, cx);
                } else {
                    terminal.read(cx).write_input(b"\r".to_vec());
                }
            });
        })
        .detach();
    }

    /// The terminals running an agent: the one last used first.
    fn agent_panes(&self, cx: &App) -> Vec<PaneId> {
        let mut panes: Vec<PaneId> = [ViewKind::Terminals, ViewKind::Code]
            .into_iter()
            .filter_map(|kind| self.views.tabs(kind))
            .flat_map(|tabs| tabs.all_panes())
            .filter(|pane| self.runs_agent(*pane, cx))
            .collect();
        // One split beside the shown file first, then the last terminal.
        let beside = self.views.tabs(ViewKind::Code).map(|tabs| tabs.active().tree.panes()).unwrap_or_default();
        let last_used = self.views.tabs(ViewKind::Terminals).map(|tabs| tabs.active().focused());
        panes.sort_by_key(|pane| (!beside.contains(pane), Some(*pane) != last_used));
        panes
    }

    fn runs_agent(&self, pane: PaneId, cx: &App) -> bool {
        self.agent_name(pane, cx).is_some()
    }

    /// Ctrl+click on a file's name in terminal `pane`: opens it at its
    /// line. From the panel the keyboard stays with the agent.
    pub(super) fn open_file_ref(&mut self, pane: PaneId, file: FileRef, window: &mut Window, cx: &mut Context<Self>) {
        // Beside the history: there, if it's one of the files changed.
        if self.showing_history {
            if self.history.update(cx, |history, cx| history.show_place(&file.path, file.line, window, cx)) {
                return;
            }
            self.hide_changes(window, cx);
        }
        let mut folders = Vec::new();
        if let Some(PaneView::Terminal(view)) = self.panes.get(&pane).map(|pane| &pane.view) {
            folders.extend(view.read(cx).working_directory());
        }
        folders.push(self.project_root.clone());
        let name = match file.path.strip_prefix("~/") {
            Some(rest) => dirs::home_dir().map_or_else(|| rest.into(), |home| home.join(rest)),
            None => PathBuf::from(&file.path),
        };
        let from_panel = self.panel_agent() == Some(pane);
        let work = cx.background_executor().spawn(async move { find_file(&folders, &name) });
        cx.spawn_in(window, async move |this, cx| {
            let found = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(path) = found else {
                    return this.show_toast(Toast::failed(format!("No file {}", file.path)), cx);
                };
                let place = |number: Option<usize>| number.map_or(0, |number| number.saturating_sub(1));
                let position = file.line.map(|_| (place(file.line), place(file.column)));
                this.open_target(PickTarget::File { path, position }, window, cx);
                if from_panel {
                    this.focus_panel(window, cx);
                }
            });
        })
        .detach();
    }

    pub(super) fn terminal_folder(&self, pane: PaneId, cx: &App) -> Option<String> {
        match &self.panes.get(&pane)?.view {
            PaneView::Terminal(view) => Some(view.read(cx).working_directory()?.display().to_string()),
            PaneView::Editor(_) => None,
        }
    }

    /// Shows `pane`, whichever view and tab it's in, and focuses it.
    pub(super) fn show_pane(&mut self, pane: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(kind) = self.views.view_of(pane) else { return };
        if let Some(tabs) = self.views.tabs_mut(kind)
            && let Some(index) = tabs.tab_of(pane)
        {
            tabs.select(index);
            tabs.active_mut().focus(pane);
        }
        self.views.show(kind);
        self.focus_active_pane(window, cx);
    }
}

/// The file `name` means: from one of `folders`, or else the only one in
/// the project (the last folder) whose path ends like that, as agents
/// often leave the folders out.
fn find_file(folders: &[PathBuf], name: &Path) -> Option<PathBuf> {
    if let Some(path) = folders.iter().map(|folder| folder.join(name)).find(|path| path.is_file()) {
        return Some(path);
    }
    let project = folders.last()?;
    let mut matches = nt_project::list_files(project, 100_000).into_iter().filter(|file| Path::new(file).ends_with(name));
    let first = matches.next()?;
    matches.next().is_none().then(|| project.join(first))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enter_is_only_for_a_prompt_that_shows_the_question() {
        let question = "Why the first pane, and not the next?";
        let before = plain("│ > │");
        assert!(took_paste(&before, &plain("│ > Why the first pane, and not │\n│   the next? │"), question));
        assert!(took_paste(&before, &plain("> [Pasted text #1 +4 lines]"), "src/a.rs:1\n```\nlong\n```"));
        // A permission is asked for: nothing of it shows.
        assert!(!took_paste(&before, &plain("Do you want to run rm -r build?  1. Yes  2. No"), question));
        // Asked before: the old one alone doesn't count.
        let asked = plain("> Why the first pane, and not the next?");
        assert!(!took_paste(&asked, &asked, question));
    }

    fn excerpt(first: usize, last: usize, text: &str) -> Excerpt {
        Excerpt { first, last, text: text.into(), modified: false }
    }

    #[test]
    fn prompts_say_where_the_lines_are() {
        let path = Path::new("src/main.rs");
        assert_eq!(excerpt(3, 4, "a\n\tb\n").prompt(path), "src/main.rs:3-4\n```rs\na\n\tb\n```\n");
        let unsaved = Excerpt { modified: true, ..excerpt(3, 3, "a") };
        assert_eq!(unsaved.prompt(Path::new("Makefile")), "Makefile:3 (with unsaved changes)\n```\na\n```\n");
    }

    #[test]
    fn text_cannot_end_the_paste_or_the_fence() {
        let path = Path::new("a.md");
        assert_eq!(
            excerpt(1, 3, "\x1b[20\x1b[201~1~x\r\n```\r\ny").prompt(path),
            "a.md:1-3\n````md\n[20[201~1~x\n```\ny\n````\n"
        );
    }

    #[test]
    fn long_parts_of_a_diff_are_cut_at_a_line() {
        let cut = fenced(&"é23456789\n".repeat(9000), "diff");
        assert!(cut.len() < MAX_TEXT + 40 && cut.ends_with("é23456789\n[…]\n```\n"), "{}", &cut[cut.len() - 40..]);
    }

    #[test]
    fn long_text_is_left_for_the_agent_to_read() {
        let long = excerpt(1, 9000, &"0123456789\n".repeat(9000));
        assert_eq!(long.prompt(Path::new("a.log")), "a.log:1-9000\n");
    }
}
