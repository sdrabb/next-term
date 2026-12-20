//! Giving part of a file to an AI agent: the lines selected in the editor
//! are put in the prompt of an agent running in a terminal (Ctrl+Shift+L,
//! `SPC a a`, the editor's right-click menu).
//!
//! What's put there is where the lines are (`src/main.rs:10-20`) and the
//! text itself, so it works with any agent and with unsaved changes. It's
//! pasted, not submitted: the terminal gets the focus, to type the question.
//!
//! Only terminals running a known agent (settings: `[[agents]]`) are
//! candidates, and only once the agent takes pastes as such: anywhere
//! else, every line would be run as a command.

use std::path::Path;

use gpui::{App, AppContext as _, Context, Window};
use nt_config::AgentConfig;
use nt_workspace::{PaneId, ViewKind};

use super::{PaneView, Workspace};
use crate::actions::SendToAgent;
use crate::picker::{PickTarget, Picker, PickerItem, PickerKind};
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

    /// "line 3" or "lines 3-9".
    fn lines(&self) -> String {
        if self.first == self.last {
            format!("line {}", self.first)
        } else {
            format!("lines {}-{}", self.first, self.last)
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
        // Control characters (a log's colours) would act as keys.
        let text: String = self
            .text
            .replace("\r\n", "\n")
            .chars()
            .filter(|ch| !ch.is_control() || matches!(ch, '\n' | '\t'))
            .collect();
        // The fence must be longer than any run of ` in the text.
        let longest = text.split(|ch| ch != '`').map(str::len).max().unwrap_or(0);
        let fence = "`".repeat(longest.max(2) + 1);
        let language = path.extension().map(|extension| extension.to_string_lossy()).unwrap_or_default();
        prompt + &format!("{fence}{language}\n{}\n{fence}\n", text.trim_end_matches('\n'))
    }
}

impl Workspace {
    /// Ctrl+Shift+L / `SPC a a`: gives the selected lines to the agent, or
    /// asks which one if several are running.
    pub(super) fn send_to_agent(&mut self, _: &SendToAgent, window: &mut Window, cx: &mut Context<Self>) {
        let agents = self.agent_panes(cx);
        match agents[..] {
            [] => {
                let names: Vec<&str> = self.config.agents.iter().map(|agent| agent.name.as_str()).collect();
                let message = format!("No AI agent is running in a terminal ({})", names.join(", "));
                self.show_toast(Toast::failed(message), cx);
            }
            [pane] => self.send_to_agent_in(pane, window, cx),
            _ => {
                let items = agents
                    .into_iter()
                    .map(|pane| PickerItem {
                        label: self.pane_title(pane, cx),
                        detail: self.terminal_folder(pane, cx).unwrap_or_default(),
                        target: PickTarget::Agent(pane),
                    })
                    .collect();
                let picker = cx.new(|cx| Picker::items(PickerKind::Agents, items, cx));
                self.show_picker_entity(picker, window, cx);
            }
        }
    }

    /// Puts the focused editor's selected lines in the prompt of the agent
    /// in `pane`, and goes there.
    pub(super) fn send_to_agent_in(&mut self, pane: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.views.focused_pane().and_then(|id| self.editor(id)) else {
            return self.show_toast(Toast::failed("Select some lines of a file first"), cx);
        };
        let editor = editor.read(cx);
        let Some(excerpt) = editor.excerpt() else {
            return self.show_toast(Toast::failed("No lines to give to the agent"), cx);
        };
        let Some(PaneView::Terminal(terminal)) = self.panes.get(&pane).map(|pane| &pane.view) else {
            return;
        };
        let terminal = terminal.read(cx);
        // The agent may have ended, or still be starting.
        if !self.runs_agent(pane, cx) || !terminal.accepts_paste() {
            return self.show_toast(Toast::failed("The agent isn't ready for text yet"), cx);
        }
        // As the agent sees it: from its own folder, if it's in there.
        let folder = terminal.working_directory();
        let path = folder
            .and_then(|folder| editor.path().strip_prefix(folder).ok())
            .unwrap_or(editor.path());
        terminal.paste_text(&excerpt.prompt(path));
        let name = editor.path().file_name().unwrap_or_default().to_string_lossy().into_owned();
        let note = if excerpt.is_too_long() { " (only where they are: too long to paste)" } else { "" };
        let toast = Toast::done(format!("Gave the agent {} of {name}{note}", excerpt.lines()));

        self.show_pane(pane, window, cx);
        self.show_toast(toast, cx);
    }

    /// The terminals running an agent: the one last used first.
    fn agent_panes(&self, cx: &App) -> Vec<PaneId> {
        let mut panes: Vec<PaneId> = [ViewKind::Terminals, ViewKind::Code]
            .into_iter()
            .filter_map(|kind| self.views.tabs(kind))
            .flat_map(|tabs| tabs.all_panes())
            .filter(|pane| self.runs_agent(*pane, cx))
            .collect();
        let last_used = self.views.tabs(ViewKind::Terminals).map(|tabs| tabs.active().focused());
        panes.sort_by_key(|pane| Some(*pane) != last_used);
        panes
    }

    fn runs_agent(&self, pane: PaneId, cx: &App) -> bool {
        let Some(PaneView::Terminal(view)) = self.panes.get(&pane).map(|pane| &pane.view) else {
            return false;
        };
        view.read(cx)
            .foreground_command()
            .is_some_and(|command| AgentConfig::find(&self.config.agents, &command).is_some())
    }

    pub(super) fn terminal_folder(&self, pane: PaneId, cx: &App) -> Option<String> {
        match &self.panes.get(&pane)?.view {
            PaneView::Terminal(view) => Some(view.read(cx).working_directory()?.display().to_string()),
            PaneView::Editor(_) => None,
        }
    }

    /// Shows `pane`, whichever view and tab it's in, and focuses it.
    fn show_pane(&mut self, pane: PaneId, window: &mut Window, cx: &mut Context<Self>) {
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

#[cfg(test)]
mod tests {
    use super::*;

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
    fn long_text_is_left_for_the_agent_to_read() {
        let long = excerpt(1, 9000, &"0123456789\n".repeat(9000));
        assert_eq!(long.prompt(Path::new("a.log")), "a.log:1-9000\n");
    }
}
