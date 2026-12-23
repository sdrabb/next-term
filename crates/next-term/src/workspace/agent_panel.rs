//! The agent beside the code: a panel in the Code view (at the right, or
//! below) with the AI agents, so that you see both at once. It stays while
//! you change file or tab.
//!
//! It has no terminals of its own: it shows those of the Terminals view
//! that run an agent. The two are never on screen together, so it's the
//! same session in both places, at the size of where it's shown.
//!
//! The History view has it too, to review commits and pull requests with.
//!
//! - Ctrl+Shift+J goes between the code and the agent (showing the panel);
//! - `SPC a s`, or "Agent" at the end of the tabs, shows and hides it;
//! - with no agent running, it offers to start one, or a plain terminal
//!   (`+` does too). That one stays in the panel as the agents do.

use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, ClickEvent, Context, DragMoveEvent, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Task, Window, div, px, relative,
};
use nt_config::AgentConfig;
use nt_workspace::{PaneId, ViewKind};

use super::{PaneView, TabTooltip, Workspace};
use crate::actions::{FocusAgent, ToggleAgentPanel};
use crate::chrome;
use crate::icons::Icon;
use crate::resize::Resize;

/// How often it's looked for agents that started or ended.
const LOOK_INTERVAL: Duration = Duration::from_secs(1);

const WIDTH: f32 = 440.0;
const HEIGHT: f32 = 280.0;
const MIN_WIDTH: f32 = 260.0;
const MIN_HEIGHT: f32 = 120.0;
/// The views' buttons at the left of the window.
const VIEW_BAR_WIDTH: f32 = 56.0;
/// What the code keeps when the panel is dragged bigger.
const CODE_MIN_WIDTH: f32 = 320.0;
const CODE_MIN_HEIGHT: f32 = 200.0;

/// What's dragged when the panel's edge is.
struct PanelResize;

/// The panel's state.
pub(super) struct AgentPanel {
    /// Whether it's shown (in the Code and History views).
    pub shown: bool,
    /// Under the code instead of at its right.
    pub below: bool,
    pub width: f32,
    pub height: f32,
    /// The terminals it shows, one tab each, with their names: those that
    /// run an agent, and `terminals`.
    agents: Vec<(PaneId, String)>,
    /// The terminals opened here without an agent.
    terminals: Vec<PaneId>,
    /// The one shown.
    active: Option<PaneId>,
    /// `+` was clicked: offers to start another.
    choosing: bool,
    /// Whether it has the keyboard, as of this frame.
    pub focused: bool,
    _watcher: Task<()>,
}

impl AgentPanel {
    pub fn new(cx: &mut Context<Workspace>) -> Self {
        let watcher = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(LOOK_INTERVAL).await;
                if this.update(cx, |this: &mut Workspace, cx| this.find_agents(cx)).is_err() {
                    break;
                }
            }
        });
        Self {
            shown: false,
            below: false,
            width: WIDTH,
            height: HEIGHT,
            agents: Vec::new(),
            terminals: Vec::new(),
            active: None,
            choosing: false,
            focused: false,
            _watcher: watcher,
        }
    }

    /// Whether it has a tab for `pane`.
    pub fn has(&self, pane: PaneId) -> bool {
        self.terminals.contains(&pane) || self.agents.iter().any(|(agent, _)| *agent == pane)
    }

    /// The state to save with the session; `None` if it was never used.
    pub fn save(&self) -> Option<nt_session::AgentPanelState> {
        let state = nt_session::AgentPanelState {
            shown: self.shown,
            below: self.below,
            width: self.width,
            height: self.height,
        };
        let unused = !self.shown && !self.below && self.width == WIDTH && self.height == HEIGHT;
        (!unused).then_some(state)
    }

    pub fn restore(&mut self, state: &nt_session::AgentPanelState) {
        self.shown = state.shown;
        self.below = state.below;
        self.width = state.width.max(MIN_WIDTH);
        self.height = state.height.max(MIN_HEIGHT);
    }
}

/// Numbers agents of the same name: "claude", "claude 2".
fn tell_apart(agents: &mut [(PaneId, String)]) {
    for index in 1..agents.len() {
        let (before, rest) = agents.split_at_mut(index);
        let name = rest[0].1.clone();
        let mut number = 1;
        while before.iter().any(|(_, taken)| *taken == rest[0].1) {
            number += 1;
            rest[0].1 = format!("{name} {number}");
        }
    }
}

impl Workspace {
    /// Whether the panel is on screen.
    pub(super) fn agent_panel_visible(&self) -> bool {
        let beside_code = self.views.active_kind() == ViewKind::Code && !self.in_full_view();
        self.agent_panel.shown && (beside_code || self.showing_history)
    }

    /// The agent the panel shows, if it's on screen.
    pub(super) fn panel_agent(&self) -> Option<PaneId> {
        (self.agent_panel_visible() && !self.agent_panel.choosing).then_some(self.agent_panel.active).flatten()
    }

    /// What an agent is called: the name the user gave its terminal, or
    /// else the program's.
    pub(super) fn agent_name(&self, pane: PaneId, cx: &gpui::App) -> Option<String> {
        let Some(PaneView::Terminal(view)) = self.panes.get(&pane).map(|pane| &pane.view) else { return None };
        let view = view.read(cx);
        let command = view.foreground_command()?;
        let agent = AgentConfig::find(&self.config.agents, &command)?;
        Some(view.custom_title().map_or_else(|| agent.name.clone(), str::to_string))
    }

    /// What a terminal opened in the panel is called, while it runs no
    /// agent.
    fn plain_terminal_name(&self, pane: PaneId, cx: &gpui::App) -> Option<String> {
        if !self.agent_panel.terminals.contains(&pane) {
            return None;
        }
        let Some(PaneView::Terminal(view)) = self.panes.get(&pane).map(|pane| &pane.view) else { return None };
        Some(view.read(cx).custom_title().unwrap_or("terminal").to_string())
    }

    /// Whether `pane` was opened in the panel as a terminal, and runs no
    /// agent now.
    pub(super) fn is_plain_terminal(&self, pane: PaneId, cx: &gpui::App) -> bool {
        self.agent_panel.terminals.contains(&pane) && self.agent_name(pane, cx).is_none()
    }

    /// Offers to start an agent, when there's none to ask.
    pub(super) fn offer_agents(&mut self, cx: &mut Context<Self>) {
        self.agent_panel.shown = true;
        self.find_agents(cx);
        // A plain terminal there would hide the offer.
        self.agent_panel.choosing = !self.agent_panel.agents.is_empty();
        cx.notify();
    }

    /// Brings the panel's tabs up to date with the agents that run in the
    /// Terminals view.
    pub(super) fn find_agents(&mut self, cx: &mut Context<Self>) {
        let panes = self.views.tabs(ViewKind::Terminals).map(|tabs| tabs.all_panes()).unwrap_or_default();
        self.agent_panel.terminals.retain(|pane| panes.contains(pane));
        let old = &self.agent_panel.agents;
        let mut agents: Vec<(PaneId, String)> = panes
            .into_iter()
            .filter_map(|pane| {
                let name = self.agent_name(pane, cx).or_else(|| self.plain_terminal_name(pane, cx)).or_else(|| {
                    // The one shown stays: it's starting, or has just
                    // ended, and what it said last may matter.
                    let shown = self.agent_panel.active == Some(pane);
                    shown.then(|| old.iter().find(|(old, _)| *old == pane).map(|(_, name)| name.clone())).flatten()
                })?;
                Some((pane, name))
            })
            .collect();
        tell_apart(&mut agents);
        let panel = &mut self.agent_panel;
        let active = panel.active.filter(|active| agents.iter().any(|(pane, _)| pane == active));
        let active = active.or(agents.first().map(|(pane, _)| *pane));
        if agents != panel.agents || active != panel.active {
            panel.agents = agents;
            panel.active = active;
            cx.notify();
        }
    }

    /// Shows agent `pane` in the panel, in the Code view.
    pub(super) fn show_agent(&mut self, pane: PaneId, cx: &mut Context<Self>) {
        self.agent_panel.shown = true;
        self.agent_panel.choosing = false;
        self.agent_panel.active = Some(pane);
        self.find_agents(cx);
        cx.notify();
    }

    /// Gives the keyboard to the panel's agent, if there is one.
    pub(super) fn focus_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pane = self.panel_agent().and_then(|pane| self.panes.get(&pane));
        if let Some(pane) = pane {
            window.focus(&pane.view.focus_handle(cx), cx);
        }
        cx.notify();
    }

    /// `SPC a s`, or the "Agent" button.
    pub(super) fn toggle_agent_panel(&mut self, _: &ToggleAgentPanel, window: &mut Window, cx: &mut Context<Self>) {
        if self.agent_panel_visible() {
            self.hide_agent_panel(window, cx);
        } else {
            self.open_agent_panel(window, cx);
        }
    }

    pub(super) fn hide_agent_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.agent_panel.shown = false;
        self.agent_panel.choosing = false;
        if self.agent_panel.focused {
            self.focus_active_pane(window, cx);
        }
        cx.notify();
    }

    /// Shows the panel, from any view, and goes to it. From an agent's own
    /// terminal, it shows that one.
    fn open_agent_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.showing_history {
            self.agent_panel.shown = true;
            self.find_agents(cx);
            return self.focus_panel(window, cx);
        }
        if self.in_full_view() {
            self.hide_changes(window, cx);
        }
        let here = self.views.focused_pane().filter(|_| self.views.active_kind() == ViewKind::Terminals);
        if let Some(pane) = here.filter(|pane| self.agent_name(*pane, cx).is_some()) {
            self.agent_panel.active = Some(pane);
        }
        self.views.show(ViewKind::Code);
        self.agent_panel.shown = true;
        self.find_agents(cx);
        self.focus_active_pane(window, cx);
        self.focus_panel(window, cx);
    }

    /// Ctrl+Shift+J: from the code to the agent, and back.
    pub(super) fn focus_agent(&mut self, _: &FocusAgent, window: &mut Window, cx: &mut Context<Self>) {
        if self.agent_panel_visible() && self.agent_panel.focused {
            self.focus_active_pane(window, cx);
        } else {
            self.open_agent_panel(window, cx);
        }
    }

    /// Starts an agent, or a plain terminal (no `agent`): a new tab of the
    /// Terminals view, shown here. `agent`: its name and command.
    fn start_in_panel(&mut self, agent: Option<(String, String)>, window: &mut Window, cx: &mut Context<Self>) {
        // Beside the history: in its repository.
        let folder = if self.showing_history { self.history.read(cx).root() } else { None };
        let (name, command) = agent.unzip();
        let Some(pane) = self.spawn_terminal(folder.as_deref(), command, window, cx) else { return cx.notify() };
        self.views.open_tab(ViewKind::Terminals, pane);
        match name {
            // Known by its name before it runs.
            Some(name) => self.agent_panel.agents.push((pane, name)),
            None => self.agent_panel.terminals.push(pane),
        }
        self.show_agent(pane, cx);
        self.focus_panel(window, cx);
    }

    // ----- Drawing -------------------------------------------------------------------

    /// The "Agent" button at the end of the tabs.
    pub(super) fn render_agent_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let shown = self.agent_panel.shown;
        let tooltip = if shown { "Hide the agent (SPC a s)" } else { "Show an AI agent or a terminal beside the code (Ctrl+Shift+J)" };
        div()
            .id("toggle-agent")
            .mr(px(3.0))
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_1p5()
            .h(px(28.0))
            .px_2()
            .rounded_md()
            .cursor_pointer()
            .text_color(if shown { chrome::text() } else { chrome::hint_text() })
            .when(shown, |button| button.bg(chrome::pane_background(true)))
            .when(!shown, |button| button.hover(|button| button.bg(chrome::divider())))
            .child(Icon::Agent.draw_sized(if shown { chrome::accent() } else { chrome::hint_text() }, 15.0))
            .child("Agent")
            .tooltip(move |_, cx| cx.new(|_| TabTooltip(tooltip.into())).into())
            .on_click(cx.listener(|this, _, window, cx| this.toggle_agent_panel(&ToggleAgentPanel, window, cx)))
            .into_any_element()
    }

    /// The panel, after the gap that resizes it.
    pub(super) fn render_agent_panel(&self, cx: &mut Context<Self>) -> [AnyElement; 2] {
        let panel = &self.agent_panel;
        let active = self.panel_agent();
        let receiving = self.broadcasting && active.is_some();
        let ring = if receiving {
            chrome::broadcast()
        } else if panel.focused {
            chrome::accent()
        } else {
            chrome::pane_background(false)
        };
        let content = match active.and_then(|pane| self.panes.get(&pane)) {
            Some(pane) => pane.view.element(),
            None => self.render_agent_choice(cx),
        };
        let surface = chrome::surface()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .bg(chrome::pane_background(panel.focused || receiving))
            .border_1()
            .border_color(ring)
            .map(|surface| match panel.below {
                // In a smaller window than it was sized for, the code keeps
                // some room.
                true => surface.w_full().h(px(panel.height)).max_h(relative(0.7)),
                false => surface.h_full().w(px(panel.width)).max_w(relative(0.55)),
            })
            .child(self.render_panel_header(cx))
            .child(div().flex_1().min_h_0().child(content));
        [self.render_panel_handle(cx), surface.into_any_element()]
    }

    /// The agents, one tab each, and what the panel can do.
    fn render_panel_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let panel = &self.agent_panel;
        let button = |id: &'static str, icon: Icon, tooltip: &'static str| {
            div()
                .id(id)
                .flex()
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .size(px(26.0))
                .rounded_md()
                .cursor_pointer()
                .hover(|button| button.bg(chrome::divider()))
                .child(icon.draw_sized(chrome::bar_text(), 14.0))
                .tooltip(move |_, cx| cx.new(|_| TabTooltip(tooltip.into())).into())
        };
        let mut tabs = div().id("agent-tabs").flex().items_center().gap_0p5().min_w_0().overflow_x_scroll();
        for (pane, name) in &panel.agents {
            let pane = *pane;
            let shown = !panel.choosing && panel.active == Some(pane);
            let waits = self.waiting.iter().any(|waiting| waiting.pane == pane);
            // As on the tabs over the code: there on the one shown, and
            // under the mouse.
            let group = gpui::SharedString::from(format!("agent-tab-{}", pane.0));
            let text = if shown { chrome::text() } else { chrome::hint_text() };
            let close = div()
                .id(("agent-tab-close", pane.0))
                .flex()
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .size(px(16.0))
                .rounded_sm()
                .hover(|button| button.bg(chrome::hint_text()))
                .when(!shown, |button| button.text_color(gpui::transparent_black()))
                .group_hover(group.clone(), |button| button.text_color(text))
                .child("×")
                .tooltip(|_, cx| cx.new(|_| TabTooltip("Close: ends what runs in it".into())).into())
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.close_pane(pane, window, cx);
                }));
            tabs = tabs.child(
                div()
                    .id(("agent-tab", pane.0))
                    .group(group)
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap_1p5()
                    .h(px(26.0))
                    .pl_2()
                    .pr_1()
                    .rounded_md()
                    .cursor_pointer()
                    .text_color(text)
                    .when(shown, |tab| tab.bg(chrome::divider()))
                    .when(waits, |tab| tab.child(chrome::attention_dot()))
                    .child(name.clone())
                    .child(close)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.show_agent(pane, cx);
                        this.focus_panel(window, cx);
                    })),
            );
        }
        let (side, side_tooltip) = if panel.below {
            (Icon::PanelRight, "Move to the right of the code")
        } else {
            (Icon::PanelBelow, "Move under the code")
        };
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_0p5()
            .h(px(34.0))
            .px_1()
            .text_xs()
            .child(tabs)
            .when(panel.agents.is_empty(), |header| {
                header.child(div().px_2().text_color(chrome::text()).font_weight(FontWeight::MEDIUM).child("Agent"))
            })
            .when(!panel.agents.is_empty(), |header| {
                header.child(button("agent-new", Icon::Plus, "Start another agent, or a terminal").on_click(cx.listener(
                    |this, _, _, cx| {
                        this.agent_panel.choosing = !this.agent_panel.choosing;
                        cx.notify();
                    },
                )))
            })
            .child(div().flex_1())
            .child(button("agent-side", side, side_tooltip).on_click(cx.listener(|this, _, _, cx| {
                this.agent_panel.below = !this.agent_panel.below;
                cx.notify();
            })))
            .child(
                button("agent-hide", Icon::Close, "Hide the panel (all goes on in Terminals)")
                    .on_click(cx.listener(|this, _, window, cx| this.hide_agent_panel(window, cx))),
            )
            .into_any_element()
    }

    /// With nothing to show: what can be started.
    fn render_agent_choice(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut list = div()
            .flex()
            .flex_col()
            .gap_1p5()
            .w_full()
            .max_w(px(420.0))
            .child(div().pb_1().text_color(chrome::text()).font_weight(FontWeight::MEDIUM).child("Start an agent or a terminal"));
        let root = if self.showing_history { self.history.read(cx).root() } else { None };
        let folder = root.as_ref().unwrap_or(&self.project_root).file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        let choice = |id: String, icon: AnyElement, label: String, detail: String| {
            div()
                .id(gpui::SharedString::from(id))
                .flex()
                .items_center()
                .gap_3()
                .px_3()
                .py_1p5()
                .rounded_md()
                .bg(chrome::bar_background())
                .cursor_pointer()
                .hover(|row| row.bg(chrome::divider()))
                .child(icon)
                .child(
                    div()
                        .min_w_0()
                        .child(div().truncate().text_color(chrome::text()).child(label))
                        .child(div().truncate().text_xs().text_color(chrome::hint_text()).child(detail)),
                )
        };
        for agent in &self.installed_agents {
            let choices = [
                ("continue", format!("Continue with {}", agent.name), format!("Last conversation in {folder}"), agent.resume.clone()),
                ("new", format!("New conversation with {}", agent.name), format!("Starts in {folder}"), agent.name.clone()),
            ];
            for (kind, label, detail, command) in choices {
                let name = agent.name.clone();
                list = list.child(
                    choice(format!("agent-{kind}-{name}"), Icon::Agent.draw(chrome::accent()).into_any_element(), label, detail)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.start_in_panel(Some((name.clone(), command.clone())), window, cx);
                        })),
                );
            }
        }
        if self.installed_agents.is_empty() {
            let names: Vec<&str> = self.config.agents.iter().map(|agent| agent.name.as_str()).collect();
            let text = format!(
                "None of these is installed: {}. Others can be added to the settings, under [[agents]].",
                names.join(", ")
            );
            list = list.child(div().text_color(chrome::hint_text()).child(text));
        }
        list = list.child(
            choice(
                "panel-terminal".into(),
                Icon::Terminal.draw(chrome::accent()).into_any_element(),
                "Terminal".into(),
                format!("A shell in {folder}"),
            )
            .on_click(cx.listener(|this, _, window, cx| this.start_in_panel(None, window, cx))),
        );
        div()
            .id("agent-choice")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .items_center()
            .p_4()
            .text_sm()
            .child(list)
            .into_any_element()
    }

    /// The gap between the code and the panel: drag it to resize the
    /// panel, double-click it for the usual size.
    fn render_panel_handle(&self, cx: &mut Context<Self>) -> AnyElement {
        let below = self.agent_panel.below;
        let gap = self.pane_gap();
        let grip = div().rounded_full().group_hover("agent-resize", |grip| grip.bg(chrome::accent()));
        div()
            .id("agent-resize")
            .group("agent-resize")
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .map(|handle| match below {
                true => handle.h(gap).w_full().cursor_row_resize().child(grip.h(px(2.0)).w_full()),
                false => handle.w(gap).h_full().cursor_col_resize().child(grip.w(px(2.0)).h_full()),
            })
            .on_drag(Resize::<PanelResize>::new(if below { self.agent_panel.height } else { self.agent_panel.width }), Resize::begin)
            .on_drag_move(cx.listener(|this, event: &DragMoveEvent<Resize<PanelResize>>, window, cx| {
                // The panel is after the gap: dragging back makes it bigger.
                let (drag, mouse) = (event.drag(cx), event.event.position);
                let (width, height) = (drag.width_from_right(mouse), drag.height_from_bottom(mouse));
                let window_size = window.viewport_size();
                let tree = if this.file_tree_visible && !this.showing_history { this.sidebar_width } else { 0.0 };
                let panel = &mut this.agent_panel;
                if panel.below {
                    let most = (f32::from(window_size.height) - CODE_MIN_HEIGHT).max(MIN_HEIGHT);
                    panel.height = height.clamp(MIN_HEIGHT, most);
                } else {
                    let most = (f32::from(window_size.width) - VIEW_BAR_WIDTH - tree - CODE_MIN_WIDTH).max(MIN_WIDTH);
                    panel.width = width.clamp(MIN_WIDTH, most);
                }
                cx.notify();
            }))
            .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                if event.click_count() == 2 {
                    this.agent_panel.width = WIDTH;
                    this.agent_panel.height = HEIGHT;
                    cx.notify();
                }
            }))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agents_of_the_same_name_get_numbers() {
        let mut agents: Vec<(PaneId, String)> =
            ["claude", "pi", "claude", "claude"].iter().enumerate().map(|(id, name)| (PaneId(id as u64), name.to_string())).collect();
        tell_apart(&mut agents);
        let names: Vec<&str> = agents.iter().map(|(_, name)| name.as_str()).collect();
        assert_eq!(names, ["claude", "pi", "claude 2", "claude 3"]);
        // Again: they keep their names.
        tell_apart(&mut agents);
        assert_eq!(agents[2].1, "claude 2");
    }
}
