//! Terminals that need you: an AI agent waiting for an answer, a build
//! that rang the bell. They're marked with the same amber dot on the
//! Terminals icon, their tab, their title and in the status bar, until you
//! look at them; `SPC a n` goes from one to the next.
//!
//! With the window in the background, an agent also shows a desktop
//! notification (setting `notify` under `[terminal]`).

use gpui::{Context, Window};
use nt_config::AgentConfig;
use nt_workspace::{PaneId, Tab, ViewKind};

use super::{PaneView, Workspace};
use crate::actions::NextWaiting;
use crate::toast::Toast;

/// A terminal that rang the bell while nobody was looking at it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Waiting {
    pub pane: PaneId,
    /// An AI agent runs in it (as of the bell); else some other program.
    pub agent: bool,
    /// Who waits: the terminal's title, or else the agent's name.
    pub name: String,
}

impl Waiting {
    /// What it says in the terminal's title.
    pub fn label(&self) -> &'static str {
        if self.agent { "Waiting for you" } else { "Rang the bell" }
    }
}

impl Workspace {
    /// The pane in front of the user: focused, and shown in the active
    /// window.
    fn looked_at(&self, window: &Window) -> Option<PaneId> {
        match () {
            _ if !window.is_window_active() => None,
            _ if self.agent_panel.focused => self.panel_agent(),
            _ if self.in_full_view() => None,
            _ => self.views.focused_pane(),
        }
    }

    /// Terminal `pane` rang the bell.
    pub(super) fn on_bell(&mut self, pane: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        if self.looked_at(window) == Some(pane) || self.waiting.iter().any(|waiting| waiting.pane == pane) {
            return;
        }
        let Some(PaneView::Terminal(view)) = self.panes.get(&pane).map(|pane| &pane.view) else { return };
        let view = view.read(cx);
        let running = view.foreground_command();
        let agent = running.and_then(|command| AgentConfig::find(&self.config.agents, &command).map(|agent| agent.name.clone()));
        let name = view.title().map(str::to_string).or(agent.clone()).unwrap_or_else(|| self.pane_title(pane, cx));
        let agent = agent.is_some();
        if agent && self.config.terminal.notify && !window.is_window_active() {
            notify(&format!("{name} is waiting for you"), self.terminal_folder(pane, cx).as_deref());
        }
        self.waiting.push(Waiting { pane, agent, name });
        cx.notify();
    }

    /// Forgets the bell of the terminal being looked at.
    pub(super) fn note_looked_at(&mut self, window: &Window) {
        if let Some(pane) = self.looked_at(window) {
            self.waiting.retain(|waiting| waiting.pane != pane);
        }
    }

    /// Whether a terminal of `tab` waits.
    pub(super) fn tab_waits(&self, tab: &Tab) -> bool {
        let panes = tab.tree.panes();
        self.waiting.iter().any(|waiting| panes.contains(&waiting.pane))
    }

    /// Whether a terminal of view `kind` waits.
    pub(super) fn view_waits(&self, kind: ViewKind) -> bool {
        self.waiting.iter().any(|waiting| self.views.view_of(waiting.pane) == Some(kind))
    }

    /// `SPC a n`: goes to the terminal waiting longest, agents first.
    pub(super) fn next_waiting(&mut self, _: &NextWaiting, window: &mut Window, cx: &mut Context<Self>) {
        let next = self.waiting.iter().find(|waiting| waiting.agent).or(self.waiting.first()).map(|waiting| waiting.pane);
        match next {
            Some(pane) => {
                if self.in_full_view() && !self.agent_panel_visible() {
                    self.hide_changes(window, cx);
                }
                // Beside the code, if that's where the agents are now.
                if self.agent_panel_visible() && self.views.view_of(pane) == Some(ViewKind::Terminals) {
                    self.show_agent(pane, cx);
                    self.focus_panel(window, cx);
                } else {
                    if self.in_full_view() {
                        self.hide_changes(window, cx);
                    }
                    self.show_pane(pane, window, cx);
                }
            }
            None => self.show_toast(Toast::done("No terminal is waiting for you"), cx),
        }
    }
}

/// Shows a desktop notification. The texts are passed as arguments, never
/// as part of a script: a program chooses its terminal's title.
fn notify(title: &str, folder: Option<&str>) {
    let folder = folder.unwrap_or_default();
    let mut command;
    if cfg!(target_os = "macos") {
        command = std::process::Command::new("osascript");
        command
            .args(["-e", "on run argv", "-e", "display notification (item 2 of argv) with title (item 1 of argv)", "-e", "end run"])
            .args([title, folder]);
    } else {
        command = std::process::Command::new("notify-send");
        command.args(["--app-name=next-term", "--icon=next-term", "--", title, folder]);
    }
    let quiet = std::process::Stdio::null;
    match command.stdin(quiet()).stdout(quiet()).stderr(quiet()).spawn() {
        // Waited for on the side, so it doesn't linger as a zombie.
        Ok(mut child) => drop(std::thread::spawn(move || child.wait())),
        Err(error) => log::debug!("no desktop notification: {error}"),
    }
}
