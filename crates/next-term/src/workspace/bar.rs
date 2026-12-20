//! The bar at the top, one compact row: the "Open" menu, the views as
//! icons (the shown one with its name), the shown view's tabs, and the
//! network and system monitor. Names and shortcuts are in the tooltips.
//!
//! The tabs get all the room that's left. When they don't fit, they scroll
//! sideways (the mouse wheel, or by showing one), and `▾` lists them.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Div, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    ParentElement as _, Rgba, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use nt_workspace::{Axis, Tab, ViewKind};

use super::rename::RenamePlace;
use super::{PaneView, TabTooltip, Workspace, render_divider};
use crate::actions::{FindFile, NewTab, OpenMenu, ShowInvestments};
use crate::icons::Icon;
use crate::picker::{PickTarget, Picker, PickerItem, PickerKind};
use crate::{chrome, syntax_theme};

/// The widest a tab gets; longer names are cut (the tooltip has it all).
const TAB_MAX_WIDTH: f32 = 240.0;

/// "Alt+2", or "Cmd+2" on macOS: the key that goes to a view.
fn view_key(number: u8) -> String {
    format!("{}+{number}", if cfg!(target_os = "macos") { "Cmd" } else { "Alt" })
}

/// A small count next to an icon.
fn badge(text: String, color: Rgba) -> Div {
    div()
        .px_1()
        .rounded_md()
        .bg(color)
        .text_color(chrome::text_on_accent())
        .child(text)
}

/// A button of the bar: an icon, with a tooltip.
fn icon_button(id: &'static str, icon: Icon, color: Rgba, tooltip: String) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_shrink_0()
        .items_center()
        .h_full()
        .px_2()
        .cursor_pointer()
        .hover(|button| button.bg(chrome::divider()))
        .child(icon.draw(color))
        .tooltip(move |_, cx| cx.new(|_| TabTooltip(tooltip.clone())).into())
}

/// A view's button: its icon, and its name while it's shown.
fn view_button(id: &'static str, icon: Icon, name: &'static str, shown: bool, tooltip: String) -> Stateful<Div> {
    let color = if shown { syntax_theme::text() } else { chrome::bar_text() };
    div()
        .id(id)
        .flex()
        .flex_shrink_0()
        .items_center()
        .gap_1()
        .h(px(24.0))
        .px_2()
        .rounded_md()
        .cursor_pointer()
        .text_color(color)
        .hover(|button| button.bg(chrome::divider()))
        .when(shown, |button| button.bg(chrome::divider()))
        .child(icon.draw(color))
        .when(shown, |button| button.child(name))
        .tooltip(move |_, cx| cx.new(|_| TabTooltip(tooltip.clone())).into())
}

impl Workspace {
    pub(super) fn render_view_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let code_shown = self.views.active_kind() == ViewKind::Code && !self.in_full_view();
        let tree_shown = self.file_tree_visible || self.views.active_tabs().is_none();
        div()
            .flex()
            .flex_row()
            .flex_shrink_0()
            .h(chrome::TAB_BAR_HEIGHT)
            .bg(chrome::bar_background())
            .text_color(chrome::bar_text())
            .text_xs()
            // "Open": a folder (the project) or a file, with the mouse; its
            // menu is the same as Ctrl+Alt+O's.
            .child(
                icon_button("open-menu", Icon::Folder, chrome::bar_text(), "Open a folder or file (Ctrl+Alt+O)".into())
                    .on_click(cx.listener(|this, _, window, cx| this.open_menu(&OpenMenu, window, cx))),
            )
            .child(self.render_view_buttons(cx))
            .child(render_divider(Axis::Horizontal))
            // In the Code view: shows / hides the file tree.
            .when(code_shown, |bar| {
                let (color, tooltip) = if tree_shown {
                    (syntax_theme::text(), "Hide the file tree (Ctrl+Shift+B)")
                } else {
                    (chrome::hint_text(), "Show the file tree (Ctrl+Shift+B)")
                };
                bar.child(
                    icon_button("toggle-file-tree", Icon::Sidebar, color, tooltip.into()).on_click(cx.listener(
                        |this, _, window, cx| this.toggle_file_tree_visibility(window, cx),
                    )),
                )
                .child(render_divider(Axis::Horizontal))
            })
            .child(self.render_tabs(cx))
            .child(self.render_tab_buttons(cx))
            .child(div().flex_1())
            .child(render_divider(Axis::Horizontal))
            .child(self.route.clone())
            .child(self.system_monitor.clone())
            .into_any_element()
    }

    /// The views, with what needs attention in each: changed files,
    /// overdue tasks, the day's change and price alerts.
    fn render_view_buttons(&self, cx: &mut Context<Self>) -> Div {
        let mut views = div().flex().flex_shrink_0().items_center().gap_0p5().pr_2();
        for kind in ViewKind::ALL {
            let shown = kind == self.views.active_kind() && !self.in_full_view();
            let (icon, tooltip) = match kind {
                ViewKind::Terminals => (Icon::Terminal, format!("Terminals ({})", view_key(1))),
                ViewKind::Code => (Icon::Code, format!("{} ({})", self.code_label(cx), view_key(2))),
            };
            views = views.child(
                view_button(kind.label(), icon, kind.label(), shown, tooltip)
                    .on_click(cx.listener(move |this, _, window, cx| this.show_view(kind, window, cx))),
            );
        }

        // The Changes view (git), with how many files changed.
        let changed = self.file_tree.read(cx).change_count();
        let tooltip = match changed {
            0 => format!("Changes ({}, F9)", view_key(3)),
            1 => format!("Changes: 1 file ({}, F9)", view_key(3)),
            count => format!("Changes: {count} files ({}, F9)", view_key(3)),
        };
        views = views.child(
            view_button("changes-view", Icon::Changes, "Changes", self.showing_changes, tooltip)
                .when(changed > 0, |button| button.child(badge(changed.to_string(), chrome::accent())))
                .on_click(cx.listener(|this, _, window, cx| {
                    if this.showing_changes {
                        this.hide_changes(window, cx);
                    } else {
                        this.show_changes(window, cx);
                    }
                })),
        );

        // The History view (commits, like gitk).
        views = views.child(
            view_button("history-view", Icon::History, "History", self.showing_history, "History (F10)".into())
                .on_click(cx.listener(|this, _, window, cx| {
                    if this.showing_history {
                        this.hide_changes(window, cx);
                    } else {
                        this.show_history(None, window, cx);
                    }
                })),
        );

        // The TODO view, with how many are overdue (in red).
        let overdue = self.todo.read(cx).overdue_count();
        let tooltip = if overdue > 0 {
            format!("TODO: {overdue} overdue ({}, F12)", view_key(4))
        } else {
            format!("TODO ({}, F12)", view_key(4))
        };
        views = views.child(
            view_button("todo-view", Icon::Todo, "TODO", self.showing_todo, tooltip)
                .when(overdue > 0, |button| button.child(badge(overdue.to_string(), syntax_theme::removed())))
                .on_click(cx.listener(|this, _, window, cx| {
                    if this.showing_todo {
                        this.hide_changes(window, cx);
                    } else {
                        this.show_todo(window, cx);
                    }
                })),
        );

        // The notebook (Zim).
        views = views.child(
            view_button("notes-view", Icon::Notes, "Notes", self.showing_notes, "Notes: your Zim notebook (SPC n n)".into())
                .on_click(cx.listener(|this, _, window, cx| {
                    if this.showing_notes {
                        this.hide_changes(window, cx);
                    } else {
                        this.show_notes(window, cx);
                    }
                })),
        );

        // The Investments view, if on: today's change (a percentage only,
        // never an amount) and price alerts.
        let Some(invest) = &self.invest else { return views };
        let (day_change, alerts) = invest.read(cx).bar_status();
        views.child(
            view_button(
                "invest-view",
                Icon::Invest,
                "Invest",
                self.showing_invest,
                format!("Investments ({})", view_key(5)),
            )
            .when_some(day_change, |button, change| {
                let color = if change >= 0.0 { syntax_theme::added() } else { syntax_theme::removed() };
                button.child(div().text_color(color).child(nt_invest::format_percent(change)))
            })
            .when(alerts > 0, |button| button.child(badge(format!("⚠ {alerts}"), syntax_theme::modified())))
            .on_click(cx.listener(|this, _, window, cx| this.toggle_investments(&ShowInvestments, window, cx)))
            // Right-click: a menu to hide the tab.
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    this.invest_pill_menu(event.position, window, cx);
                }),
            ),
        )
    }

    /// "Code", with the project's name.
    fn code_label(&self, cx: &App) -> String {
        match self.file_tree.read(cx).root().and_then(|root| root.file_name()) {
            Some(name) => format!("Code · {}", name.to_string_lossy()),
            None => "Code".into(),
        }
    }

    /// The shown view's tabs, scrolling sideways when they don't fit.
    fn render_tabs(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let mut row = div()
            .id("tabs")
            .flex()
            .h_full()
            .min_w_0()
            .overflow_x_scroll()
            .track_scroll(&self.tab_scroll);
        if let Some(tabs) = self.views.active_tabs() {
            for (index, tab) in tabs.iter().enumerate() {
                row = row.child(self.render_tab(index, tab, index == tabs.active_index(), cx));
            }
        }
        row
    }

    fn render_tab(&self, index: usize, tab: &Tab, is_active: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let pane = tab.focused();
        let (title, modified) = self.tab_label(pane, cx);
        let input = self.render_rename(pane, RenamePlace::Tab, cx);
        let full_title = self.pane_title(tab.focused(), cx);
        let group = SharedString::from(format!("tab-{index}"));
        let text = if is_active { syntax_theme::text() } else { chrome::bar_text() };
        // The close button, as in VS Code: × on the active tab and when the
        // tab is hovered; ● for unsaved changes, which turns into × when the
        // button itself is hovered.
        let button_group = SharedString::from(format!("close-tab-{index}"));
        let transparent = gpui::transparent_black();
        let mark = |symbol: &'static str| div().absolute().child(symbol);
        let cross = mark("×")
            .when(!is_active || modified, |cross| cross.text_color(transparent))
            .when(!modified, |cross| cross.group_hover(group.clone(), |cross| cross.text_color(text)))
            .group_hover(button_group.clone(), |cross| cross.text_color(text));
        let close = div()
            .id(("close-tab", index))
            .group(button_group.clone())
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .size(px(16.0))
            .rounded_sm()
            .flex_shrink_0()
            .hover(|button| button.bg(chrome::divider()))
            .when(modified, |button| {
                button.child(
                    mark("●")
                        .text_color(syntax_theme::modified())
                        .group_hover(button_group, |dot| dot.text_color(transparent)),
                )
            })
            .child(cross)
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.close_tab(index, window, cx);
            }));
        div()
            .id(("tab", index))
            .group(group)
            .relative()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_1()
            .h_full()
            .pl_3()
            .pr_1()
            // While it's being named, the whole name shows.
            .when(input.is_none(), |tab| tab.max_w(px(TAB_MAX_WIDTH)))
            .text_color(text)
            .border_r_1()
            .border_color(chrome::divider())
            // The shown tab joins the panes below it, under a thin line.
            .when(is_active, |tab| {
                tab.bg(chrome::window_background())
                    .child(div().absolute().top_0().left_0().w_full().h(px(2.0)).bg(chrome::accent()))
            })
            .when(!is_active, |tab| tab.hover(|tab| tab.bg(chrome::divider())))
            .tooltip(move |_, cx| cx.new(|_| TabTooltip(full_title.clone())).into())
            .child(input.unwrap_or_else(|| div().truncate().child(title).into_any_element()))
            .child(close)
            // Clicking a tab shows it, a double-click names its terminal;
            // a middle-click closes it.
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.update_tabs(window, cx, |tabs| tabs.select(index));
                if event.click_count() == 2 {
                    this.start_rename(pane, RenamePlace::Tab, window, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Middle,
                cx.listener(move |this, _, window, cx| this.close_tab(index, window, cx)),
            )
            // Right-click: Close, Close others, ... Close all.
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.tab_menu(index, event.position, window, cx);
                }),
            )
    }

    /// After the tabs: `+` (a terminal, or in the Code view a file), and
    /// the list of the tabs when there are several.
    fn render_tab_buttons(&self, cx: &mut Context<Self>) -> Div {
        let in_code = self.views.active_kind() == ViewKind::Code;
        let tooltip = if in_code { "Open a file of the project (SPC p f)" } else { "New terminal (Ctrl+Shift+T)" };
        let several = self.views.active_tabs().is_some_and(|tabs| tabs.len() > 1);
        div()
            .flex()
            .flex_shrink_0()
            .h_full()
            .child(
                icon_button("new-tab", Icon::Plus, chrome::bar_text(), tooltip.into()).on_click(cx.listener(
                    move |this, _, window, cx| {
                        if in_code {
                            this.find_file(&FindFile, window, cx);
                        } else {
                            this.new_tab(&NewTab, window, cx);
                        }
                    },
                )),
            )
            .when(several, |buttons| {
                buttons.child(
                    icon_button("list-tabs", Icon::ChevronDown, chrome::bar_text(), "List the open tabs".into())
                        .on_click(cx.listener(|this, _, window, cx| this.list_tabs(window, cx))),
                )
            })
    }

    /// `▾`: the shown view's tabs in a list, to pick one by typing.
    fn list_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tabs) = self.views.active_tabs() else { return };
        let items: Vec<PickerItem> = tabs
            .iter()
            .map(|tab| {
                let pane = tab.focused();
                // Files with their path: two can have the same name.
                let label = match self.panes.get(&pane).map(|pane| &pane.view) {
                    Some(PaneView::Editor(view)) => view.read(cx).title(),
                    _ => self.pane_title(pane, cx),
                };
                PickerItem { label, detail: String::new(), target: PickTarget::Tab(pane) }
            })
            .collect();
        let picker = cx.new(|cx| Picker::items(PickerKind::Tabs, items, cx));
        self.show_picker_entity(picker, window, cx);
    }

    /// Scrolls the tabs to the shown one whenever another is shown, tabs
    /// were opened or closed, or their room changed (the window's size, the
    /// system monitor's first figures). Not otherwise: the wheel can look
    /// around.
    pub(super) fn keep_shown_tab_in_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let width = self.tab_scroll.bounds().size.width;
        let shown = self
            .views
            .active_tabs()
            .map(|tabs| (self.views.active_kind(), tabs.active_index(), tabs.len(), width));
        let moved = shown != self.tab_in_view;
        self.tab_in_view = shown;
        let Some((_, index, _, _)) = shown else { return };
        if moved {
            self.tab_scroll.scroll_to_item(index);
        }
        // Where a new tab is, and how much room there is, is only known
        // once this frame has been drawn.
        cx.on_next_frame(window, move |this, _, cx| {
            if moved || this.tab_scroll.bounds().size.width != width {
                this.tab_scroll.scroll_to_item(index);
                cx.notify();
            }
        });
    }
}
