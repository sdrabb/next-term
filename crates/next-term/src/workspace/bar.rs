//! The bar of views at the left (icons with their names, in three groups:
//! work, git, yours) and the row of tabs above the panes. Shortcuts are in
//! the tooltips.
//!
//! The tabs get all the room there is. When they don't fit, they scroll
//! sideways (the mouse wheel, or by showing one), and `▾` lists them.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Div, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    ParentElement as _, Rgba, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use nt_workspace::{Tab, ViewKind};

use super::rename::RenamePlace;
use super::{PaneView, TabTooltip, Workspace};
use crate::actions::{FindFile, NewTab, ShowInvestments};
use crate::icons::Icon;
use crate::picker::{PickTarget, Picker, PickerItem, PickerKind};
use crate::{chrome, syntax_theme};

/// The widest a tab gets; longer names are cut (the tooltip has it all).
const TAB_MAX_WIDTH: f32 = 240.0;

const BAR_BUTTONS: [&str; 7] = ["Terminals", "Code", "Changes", "History", "Notes", "Invest", "Open"];

struct DraggedButton(&'static str);

fn button_order(saved: &[String]) -> Vec<&'static str> {
    let mut order = Vec::new();
    for name in saved.iter().map(String::as_str).chain(BAR_BUTTONS) {
        if let Some(&id) = BAR_BUTTONS.iter().find(|&&id| id == name)
            && !order.contains(&id)
        {
            order.push(id);
        }
    }
    order
}

fn move_button(saved: &mut Vec<String>, source: &str, target: &str) {
    let mut order = button_order(saved);
    let index = |name| order.iter().position(|&item| item == name);
    if let (Some(from), Some(to)) = (index(source), index(target))
        && from != to
    {
        let moved = order.remove(from);
        order.insert(to, moved);
        *saved = if order == BAR_BUTTONS { Vec::new() } else { order.into_iter().map(str::to_owned).collect() };
    }
}

/// "Alt+2", or "Cmd+2" on macOS: the key that goes to a view.
fn view_key(number: u8) -> String {
    format!("{}+{number}", if cfg!(target_os = "macos") { "Cmd" } else { "Alt" })
}

#[cfg(test)]
mod order_tests {
    use super::*;

    #[test]
    fn drops_move_to_the_target_slot_in_either_direction() {
        let mut saved = Vec::new();
        move_button(&mut saved, "Open", "Terminals");
        assert_eq!(button_order(&saved), ["Open", "Terminals", "Code", "Changes", "History", "Notes", "Invest"]);
        move_button(&mut saved, "Open", "Invest");
        assert!(saved.is_empty());
    }

    #[test]
    fn restored_order_keeps_each_known_button_once() {
        let saved = ["Notes", "Unknown", "Code", "Notes"].map(str::to_owned);
        assert_eq!(button_order(&saved), ["Notes", "Code", "Terminals", "Changes", "History", "Invest", "Open"]);
    }
}

/// A small count at an icon's corner.
fn badge(text: String, background: Rgba, color: Rgba) -> Div {
    div()
        .absolute()
        .top(px(1.0))
        .right(px(2.0))
        .min_w(px(15.0))
        .px(px(3.0))
        .flex()
        .justify_center()
        .rounded_full()
        .bg(background)
        .text_color(color)
        .text_size(px(10.0))
        .line_height(px(15.0))
        .child(text)
}

/// A count that's only for information (changed files).
fn count_badge(text: String) -> Div {
    badge(text, chrome::divider(), chrome::text())
}

/// A button of the bar: an icon, with a tooltip.
fn icon_button(id: &'static str, icon: Icon, color: Rgba, tooltip: String) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .size(px(28.0))
        .rounded_md()
        .cursor_pointer()
        .hover(|button| button.bg(chrome::divider()))
        .child(icon.draw(color))
        .tooltip(move |_, cx| cx.new(|_| TabTooltip(tooltip.clone())).into())
}

/// A view's button: its icon, with its name under it if `named`.
fn view_button(id: &'static str, icon: Icon, name: &'static str, shown: bool, named: bool, tooltip: String) -> Stateful<Div> {
    let color = if shown { chrome::text() } else { chrome::hint_text() };
    div()
        .id(id)
        .relative()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .gap(px(3.0))
        .w_full()
        .h(px(if named { 46.0 } else { 36.0 }))
        .rounded_md()
        .cursor_pointer()
        .text_color(color)
        .text_size(px(11.0))
        .line_height(px(13.0))
        .hover(|button| button.bg(chrome::divider()))
        .when(shown, |button| button.bg(chrome::pane_background(true)))
        .child(icon.draw_sized(if shown { chrome::accent() } else { color }, 18.0))
        .when(named, |button| button.child(name))
        .tooltip(move |_, cx| cx.new(|_| TabTooltip(tooltip.clone())).into())
}

impl Workspace {
    /// The bar at the left: grouped by default, or in the user's order.
    pub(super) fn render_view_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let names = self.config.appearance.view_names;
        let order = button_order(&self.view_bar_order);
        let mut buttons = self.render_view_buttons(cx);
        buttons.push(("Open", view_button("open-menu", Icon::Folder, "Open", false, names, "Open a folder or file (Ctrl+Alt+O)".into())
            .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                this.show_menu(None, this.open_menu_entries(), event.position(), window, cx);
            }))));
        buttons.sort_by_key(|(id, _)| order.iter().position(|item| item == id));
        let mut bar = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .w(chrome::view_bar_width(names))
            .h_full()
            .px(px(6.0))
            .py(px(8.0))
            .gap_0p5()
            .id("view-bar")
            .overflow_y_scroll();
        for (id, button) in buttons {
            if id == "Open" && order.last() == Some(&id) {
                bar = bar.child(div().flex_1());
            } else if order == BAR_BUTTONS && matches!(id, "Changes" | "Notes") {
                bar = bar.child(div().h(px(16.0)).flex_shrink_0());
            }
            bar = bar.child(button
                .on_drag(DraggedButton(id), move |_, _, _, cx| cx.new(|_| TabTooltip(id.into())))
                .drag_over::<DraggedButton>(|style, _, _, _| style.bg(chrome::divider()))
                .on_drop(cx.listener(move |this, dragged: &DraggedButton, _, cx| {
                    move_button(&mut this.view_bar_order, dragged.0, id);
                    cx.notify();
                })));
        }
        bar.into_any_element()
    }

    /// The row above the panes: the shown view's tabs.
    pub(super) fn render_tab_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let code_shown = self.views.active_kind() == ViewKind::Code;
        let tree_shown = self.file_tree_visible || self.views.active_tabs().is_none();
        div()
            .flex()
            .flex_row()
            .flex_shrink_0()
            .items_center()
            .gap_1()
            .h(chrome::TAB_BAR_HEIGHT)
            .text_color(chrome::bar_text())
            .text_xs()
            // In the Code view: shows / hides the file tree.
            .when(code_shown, |bar| {
                let (color, tooltip) = if tree_shown {
                    (chrome::text(), "Hide the file tree (Ctrl+Shift+B)")
                } else {
                    (chrome::hint_text(), "Show the file tree (Ctrl+Shift+B)")
                };
                bar.child(
                    icon_button("toggle-file-tree", Icon::Sidebar, color, tooltip.into()).on_click(cx.listener(
                        |this, _, window, cx| this.toggle_file_tree_visibility(window, cx),
                    )),
                )
            })
            .child(self.render_tabs(cx))
            .child(self.render_tab_buttons(cx))
            .when(code_shown, |bar| bar.child(div().flex_1()).child(self.render_agent_button(cx)))
            .into_any_element()
    }

    /// The views, with what needs attention in each: changed files,
    /// overdue tasks, the day's change and price alerts.
    fn render_view_buttons(&self, cx: &mut Context<Self>) -> Vec<(&'static str, Stateful<Div>)> {
        let names = self.config.appearance.view_names;
        let mut buttons = Vec::new();
        for kind in ViewKind::ALL {
            let shown = kind == self.views.active_kind() && !self.in_full_view();
            let (icon, tooltip) = match kind {
                ViewKind::Terminals => (Icon::Terminal, format!("Terminals ({})", view_key(1))),
                ViewKind::Code => (Icon::Code, format!("{} ({})", self.code_label(cx), view_key(2))),
            };
            let waits = self.view_waits(kind);
            buttons.push((kind.label(),
                view_button(kind.label(), icon, kind.label(), shown, names, tooltip)
                    .when(waits, |button| button.child(chrome::attention_dot().absolute().top(px(5.0)).right(px(14.0))))
                    .on_click(cx.listener(move |this, _, window, cx| this.show_view(kind, window, cx))),
            ));
        }

        // The Changes view (git), with how many files changed.
        let changed = self.file_tree.read(cx).change_count();
        let tooltip = match changed {
            0 => format!("Changes ({}, F9)", view_key(3)),
            1 => format!("Changes: 1 file ({}, F9)", view_key(3)),
            count => format!("Changes: {count} files ({}, F9)", view_key(3)),
        };
        buttons.push(("Changes",
            view_button("changes-view", Icon::Changes, "Changes", self.showing_changes, names, tooltip)
                .when(changed > 0, |button| button.child(count_badge(changed.to_string())))
                .on_click(cx.listener(|this, _, window, cx| {
                    if this.showing_changes {
                        this.hide_changes(window, cx);
                    } else {
                        this.show_changes(window, cx);
                    }
                })),
        ));

        // The History view (commits, like gitk).
        buttons.push(("History",
            view_button("history-view", Icon::History, "History", self.showing_history, names, "History (F10)".into())
                .on_click(cx.listener(|this, _, window, cx| {
                    if this.showing_history {
                        this.hide_changes(window, cx);
                    } else {
                        this.show_history(None, window, cx);
                    }
                })),
        ));

        // The notebook (Zim).
        buttons.push(("Notes",
            view_button("notes-view", Icon::Notes, "Notes", self.showing_notes, names, format!("Notes ({}, F12)", view_key(4)))
                .on_click(cx.listener(|this, _, window, cx| {
                    if this.showing_notes {
                        this.hide_changes(window, cx);
                    } else {
                        this.show_notes(window, cx);
                    }
                })),
        ));

        // The Investments view, if on: today's change (a percentage only,
        // never an amount) and price alerts.
        let Some(invest) = &self.invest else { return buttons };
        let (day_change, alerts) = invest.read(cx).bar_status();
        buttons.push(("Invest",
            view_button(
                "invest-view",
                Icon::Invest,
                "Invest",
                self.showing_invest,
                // Its name gives way to the day's change.
                names && day_change.is_none(),
                format!("Investments ({})", view_key(5)),
            )
            .when_some(day_change, |button, change| {
                let color = if change >= 0.0 { syntax_theme::added() } else { syntax_theme::removed() };
                button.child(div().text_color(color).child(nt_invest::format_percent(change)))
            })
            .when(alerts > 0, |button| {
                button.child(badge(format!("{alerts}"), syntax_theme::removed(), chrome::text_on_accent()))
            })
            .on_click(cx.listener(|this, _, window, cx| this.toggle_investments(&ShowInvestments, window, cx)))
            // Right-click: a menu to hide the tab.
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    this.invest_pill_menu(event.position, window, cx);
                }),
            ),
        ));
        buttons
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
            .gap_0p5()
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
        let text = if is_active { chrome::text() } else { chrome::hint_text() };
        let waits = self.tab_waits(tab);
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
            .gap_1p5()
            .h(px(28.0))
            .rounded_md()
            .pl_3()
            .pr_1p5()
            // While it's being named, the whole name shows.
            .when(input.is_none(), |tab| tab.max_w(px(TAB_MAX_WIDTH)))
            .text_color(text)
            // The shown tab is a surface like the focused pane's.
            .when(is_active, |tab| tab.bg(chrome::pane_background(true)))
            .when(!is_active, |tab| tab.hover(|tab| tab.bg(chrome::divider())))
            .tooltip(move |_, cx| cx.new(|_| TabTooltip(full_title.clone())).into())
            .when(waits, |tab| tab.child(chrome::attention_dot()))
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
