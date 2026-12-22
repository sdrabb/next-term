//! What a view with nothing open shows: things to start at the left, places
//! to go back to at the right.

use std::path::Path;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Div, FontWeight, InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString,
    Stateful, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use nt_config::AgentConfig;
use nt_workspace::ViewKind;

use super::Workspace;
use crate::actions::{CommandPalette, FindFile, OpenFolder};
use crate::chrome;
use crate::icons::Icon;

/// The most recent projects listed.
const PROJECTS: usize = 6;

/// The agents among `agents` whose program is on the `PATH`.
pub(super) fn installed_agents(agents: &[AgentConfig]) -> Vec<AgentConfig> {
    let folders: Vec<_> = std::env::var_os("PATH").map(|path| std::env::split_paths(&path).collect()).unwrap_or_default();
    agents.iter().filter(|agent| folders.iter().any(|folder| folder.join(&agent.name).is_file())).cloned().collect()
}

/// `path` from the home folder, as `~/...`.
fn short_path(path: &Path) -> String {
    match dirs::home_dir().and_then(|home| path.strip_prefix(home).ok().map(Path::to_path_buf)) {
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

/// Something to start: an icon, what it does, and its keys (or where).
fn action(id: impl Into<SharedString>, icon: Icon, label: impl Into<SharedString>, end: Div) -> Stateful<Div> {
    div()
        .id(id.into())
        .flex()
        .items_center()
        .gap_3()
        .h(px(40.0))
        .px_3()
        .rounded_md()
        .bg(chrome::window_background())
        .text_color(chrome::text())
        .cursor_pointer()
        .hover(|row| row.bg(chrome::divider()))
        .child(icon.draw(chrome::accent()))
        .child(div().flex_1().min_w_0().truncate().child(label.into()))
        .child(end)
}

fn heading(text: &'static str) -> Div {
    div().px_3().pb_1().text_color(chrome::bar_text()).font_weight(FontWeight::MEDIUM).child(text)
}

impl Workspace {
    pub(super) fn render_start(&self, cx: &mut Context<Self>) -> AnyElement {
        let leader = self.leader_key.as_ref().map_or("SPC".to_string(), |key| key.label().to_string());
        let mut left = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(260.0))
            .max_w(px(380.0))
            .gap_1p5()
            .child(heading("Start"))
            .child(
                action("start-terminal", Icon::Terminal, "New terminal", chrome::key("Ctrl+Shift+T"))
                    .on_click(cx.listener(|this, _, window, cx| this.start_terminal(None, window, cx))),
            )
            .child(
                action("start-file", Icon::Code, "Find a file", chrome::key(format!("{leader} p f")))
                    .on_click(cx.listener(|this, _, window, cx| this.find_file(&FindFile, window, cx))),
            )
            .child(
                action("start-folder", Icon::Folder, "Open a folder", chrome::key("Ctrl+Alt+O"))
                    .on_click(cx.listener(|this, _, window, cx| this.open_folder(&OpenFolder, window, cx))),
            )
            .child(
                action("start-commands", Icon::Search, "All commands", chrome::key(format!("{leader} Space")))
                    .on_click(cx.listener(|this, _, window, cx| this.command_palette(&CommandPalette, window, cx))),
            );
        if !self.installed_agents.is_empty() {
            left = left.child(div().h(px(18.0))).child(heading("Continue with an agent"));
            for agent in &self.installed_agents {
                let resume = agent.resume.clone();
                left = left.child(
                    action(
                        format!("start-agent-{}", agent.name),
                        Icon::Agent,
                        format!("{}, last conversation", agent.name),
                        div(),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.start_terminal(Some(resume.clone()), window, cx);
                    })),
                );
            }
        }

        let projects: Vec<_> = self
            .recent
            .existing_projects()
            .into_iter()
            .filter(|project| *project != self.project_root)
            .take(PROJECTS)
            .collect();
        let mut right = div().flex().flex_col().flex_1().min_w(px(220.0)).max_w(px(380.0)).child(heading("Recent projects"));
        for (index, project) in projects.iter().enumerate() {
            let name = project.file_name().map_or_else(|| project.display().to_string(), |name| name.to_string_lossy().into_owned());
            let target = project.clone();
            right = right.child(
                div()
                    .id(("start-project", index))
                    .flex()
                    .flex_col()
                    .justify_center()
                    .h(px(46.0))
                    .px_3()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(|row| row.bg(chrome::divider()))
                    .child(div().truncate().text_color(chrome::text()).child(name))
                    .child(div().truncate().text_xs().text_color(chrome::hint_text()).child(short_path(project)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.set_project_root(target.clone(), cx);
                        this.reveal_in_tree(&target, window, cx);
                    })),
            );
        }

        div()
            .id("start")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .items_center()
            .justify_center()
            .p_4()
            .text_sm()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_center()
                    .gap_x(px(48.0))
                    .gap_y(px(28.0))
                    .w_full()
                    .child(left)
                    .when(!projects.is_empty(), |page| page.child(right)),
            )
            .into_any_element()
    }

    /// Opens a terminal in the project's folder as a new tab of the
    /// Terminals view; `command` (an agent's) is typed into it.
    fn start_terminal(&mut self, command: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.spawn_terminal(None, command, window, cx) {
            self.views.open_tab(ViewKind::Terminals, id);
            self.views.show(ViewKind::Terminals);
            self.focus_active_pane(window, cx);
        }
    }
}
