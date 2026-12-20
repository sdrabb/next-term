//! The TODO view: your tasks (one list for every project, in
//! `~/.config/next-term/TODO.md`) and the TODO comments in the project's
//! code, with dates (see `nt_project::todo`).
//!
//! Two tabs (Tab switches):
//! - **Tasks**: `TODO.md`'s tasks by due date (Overdue, Today, This week,
//!   Later, No date, Done). `a` adds one (`due:fri`, `due:+3d`,
//!   `due:2026-12-20` in the text set the date), `x` (or a click on its
//!   box) marks it done, `e` edits it, `d` deletes it (after asking).
//! - **In the code**: `TODO`, `FIXME`, `HACK`, `XXX`, `BUG` comments, by
//!   due date then oldest first, with who wrote them and when (git blame).
//!   `m` shows only yours.
//!
//! In both: `j` / `k` move, Enter (or a double-click) opens the line, `/`
//! filters, `h` hides done tasks, `r` re-reads, Escape or `q` leaves.
//!
//! `TODO.md` is re-read every few seconds (it may be edited elsewhere); the
//! code is scanned when the view is shown, and on `r`. The bar shows how
//! many are overdue.

use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, ClickEvent, Context, ElementId, EventEmitter, FocusHandle, Focusable,
    FontWeight, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render,
    Rgba, ScrollStrategy, SharedString, StatefulInteractiveElement as _, Styled as _, Task,
    UniformListScrollHandle, Window, div, px, uniform_list,
};
use jiff::civil::Date;
use nt_project::todo::{self, CodeTodo, Due, Task as TodoTask};

use crate::actions::{Copy, Paste};
use crate::line_input::{LineInput, LineKey};
use crate::{chrome, syntax_theme};

const ROW_HEIGHT: f32 = 24.0;
/// How often `TODO.md` is re-read.
const TASKS_INTERVAL: Duration = Duration::from_secs(3);
/// How often the code is re-scanned while the view isn't shown (for the
/// bar's overdue count).
const CODE_INTERVAL: Duration = Duration::from_secs(300);

/// What the TODO view asks its owner to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TodoEvent {
    /// Open this file at this line (from 0).
    OpenFile(PathBuf, usize),
    /// Leave the view.
    Close,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TabKind {
    Tasks,
    Code,
}

/// A row of the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Row {
    /// A group's title and how many it has.
    Header(&'static str, usize),
    Task(usize),
    Code(usize),
}

/// What's typed in the line under the header.
#[derive(Debug, Clone, PartialEq, Eq)]
enum InputFor {
    Add,
    /// Edit the task on this line of TODO.md.
    Edit(usize),
    Filter,
}

pub struct TodoView {
    /// The project whose code is scanned.
    root: PathBuf,
    /// The folder of the tasks' `TODO.md`, the same for every project.
    tasks_dir: PathBuf,
    today: Date,
    tasks: Vec<TodoTask>,
    code: Vec<CodeTodo>,
    /// The user's git email (for "mine only").
    my_email: Option<String>,
    tab: TabKind,
    rows: Vec<Row>,
    selected: usize,
    filter: String,
    mine_only: bool,
    hide_done: bool,
    input: Option<(InputFor, LineInput)>,
    /// A task to delete, waiting for a yes (its line).
    confirm_delete: Option<usize>,
    message: Option<(String, bool)>,
    scanning: bool,
    visible: bool,
    focus_handle: FocusHandle,
    scroll: UniformListScrollHandle,
    scan_task: Option<Task<()>>,
    _poll: Task<()>,
}

impl EventEmitter<TodoEvent> for TodoView {}

impl Focusable for TodoView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl TodoView {
    pub fn new(root: &Path, cx: &mut Context<Self>) -> Self {
        let mut view = Self {
            root: root.to_path_buf(),
            tasks_dir: tasks_dir(),
            today: todo::today(),
            tasks: Vec::new(),
            code: Vec::new(),
            my_email: None,
            tab: TabKind::Tasks,
            rows: Vec::new(),
            selected: 0,
            filter: String::new(),
            mine_only: false,
            hide_done: false,
            input: None,
            confirm_delete: None,
            message: None,
            scanning: false,
            visible: false,
            focus_handle: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
            scan_task: None,
            _poll: Self::poll(cx),
        };
        view.read_tasks();
        view.scan_code(cx);
        view
    }

    /// Re-reads TODO.md every few seconds; re-scans the code now and then
    /// while hidden (for the overdue count).
    fn poll(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            let mut waited = Duration::ZERO;
            loop {
                cx.background_executor().timer(TASKS_INTERVAL).await;
                waited += TASKS_INTERVAL;
                let rescan = waited >= CODE_INTERVAL;
                if rescan {
                    waited = Duration::ZERO;
                }
                let alive = this.update(cx, |this, cx| {
                    this.today = todo::today();
                    if this.read_tasks() {
                        this.rebuild_rows();
                        cx.notify();
                    }
                    if rescan && !this.visible {
                        this.scan_code(cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
    }

    /// The project whose code is listed; the tasks stay the same.
    pub fn set_root(&mut self, root: &Path, cx: &mut Context<Self>) {
        if self.root != root {
            self.root = root.to_path_buf();
            self.code.clear();
            self.scan_code(cx);
            self.rebuild_rows();
            cx.notify();
        }
    }

    pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        self.visible = visible;
        if visible {
            self.today = todo::today();
            self.read_tasks();
            self.scan_code(cx);
            self.rebuild_rows();
        }
        cx.notify();
    }

    /// How many open tasks and code TODOs are past their date.
    pub fn overdue_count(&self) -> usize {
        let tasks = self
            .tasks
            .iter()
            .filter(|task| !task.done && Due::of(task.due, self.today) == Due::Overdue)
            .count();
        let code = self.code.iter().filter(|todo| Due::of(todo.due, self.today) == Due::Overdue).count();
        tasks + code
    }

    /// Re-reads TODO.md. Returns whether it changed.
    fn read_tasks(&mut self) -> bool {
        let (_, tasks) = todo::read_tasks(&self.tasks_dir, self.today);
        if tasks == self.tasks {
            return false;
        }
        self.tasks = tasks;
        true
    }

    /// Scans the code (in the background).
    fn scan_code(&mut self, cx: &mut Context<Self>) {
        if self.scan_task.is_some() {
            return;
        }
        self.scanning = true;
        let root = self.root.clone();
        let today = self.today;
        let work = cx.background_executor().spawn(async move {
            let email = std::process::Command::new("git")
                .arg("-C")
                .arg(&root)
                .args(["config", "user.email"])
                .output()
                .ok()
                .filter(|output| output.status.success())
                .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
                .filter(|email| !email.is_empty());
            (root.clone(), todo::scan_code(&root, today), email)
        });
        self.scan_task = Some(cx.spawn(async move |this, cx| {
            let (root, code, email) = work.await;
            let _ = this.update(cx, |this, cx| {
                this.scan_task = None;
                this.scanning = false;
                if root != this.root {
                    return this.scan_code(cx); // The project changed meanwhile.
                }
                this.code = code;
                this.my_email = email;
                this.rebuild_rows();
                cx.notify();
            });
        }));
    }

    // ----- The list ----------------------------------------------------------------

    fn matches_filter(&self, texts: &[&str]) -> bool {
        if self.filter.is_empty() {
            return true;
        }
        let filter = self.filter.to_lowercase();
        texts.iter().any(|text| text.to_lowercase().contains(&filter))
    }

    /// Groups and orders the rows of the shown tab.
    fn rebuild_rows(&mut self) {
        let selected_row = self.rows.get(self.selected).copied();
        let mut rows = Vec::new();
        let groups = [Due::Overdue, Due::Today, Due::ThisWeek, Due::Later, Due::NoDate];
        match self.tab {
            TabKind::Tasks => {
                for group in groups {
                    let mut items: Vec<usize> = (0..self.tasks.len())
                        .filter(|&i| {
                            let task = &self.tasks[i];
                            !task.done && Due::of(task.due, self.today) == group && self.matches_filter(&[&task.text])
                        })
                        .collect();
                    items.sort_by_key(|&i| (self.tasks[i].due, self.tasks[i].line));
                    if !items.is_empty() {
                        rows.push(Row::Header(group.title(), items.len()));
                        rows.extend(items.into_iter().map(Row::Task));
                    }
                }
                if !self.hide_done {
                    let mut done: Vec<usize> = (0..self.tasks.len())
                        .filter(|&i| self.tasks[i].done && self.matches_filter(&[&self.tasks[i].text]))
                        .collect();
                    done.sort_by_key(|&i| std::cmp::Reverse(self.tasks[i].done_on));
                    if !done.is_empty() {
                        rows.push(Row::Header("Done", done.len()));
                        rows.extend(done.into_iter().map(Row::Task));
                    }
                }
            }
            TabKind::Code => {
                for group in groups {
                    let mut items: Vec<usize> = (0..self.code.len())
                        .filter(|&i| {
                            let todo = &self.code[i];
                            Due::of(todo.due, self.today) == group
                                && (!self.mine_only || (todo.email.is_some() && todo.email == self.my_email))
                                && self.matches_filter(&[
                                    &todo.text,
                                    &todo.path,
                                    &todo.tag,
                                    todo.author.as_deref().unwrap_or(""),
                                ])
                        })
                        .collect();
                    // By date, then oldest first (not committed yet: last).
                    items.sort_by_key(|&i| (self.code[i].due, self.code[i].time.unwrap_or(i64::MAX)));
                    if !items.is_empty() {
                        rows.push(Row::Header(group.title(), items.len()));
                        rows.extend(items.into_iter().map(Row::Code));
                    }
                }
            }
        }
        self.rows = rows;
        // Stay on the same item if it's still there, else on a non-header.
        self.selected = selected_row
            .and_then(|row| self.rows.iter().position(|r| *r == row))
            .unwrap_or(self.selected)
            .min(self.rows.len().saturating_sub(1));
        self.move_selection(0);
    }

    /// Moves the selection by `delta` rows, skipping group titles.
    fn move_selection(&mut self, delta: isize) {
        if self.rows.is_empty() {
            return;
        }
        let last = self.rows.len() as isize - 1;
        let is_item = |index: isize| !matches!(self.rows[index as usize], Row::Header(..));
        let step = if delta >= 0 { 1 } else { -1 };
        let mut index = (self.selected as isize + delta).clamp(0, last);
        // Off a title: on in the same direction, else back.
        while (0..=last).contains(&index) && !is_item(index) {
            index += step;
        }
        if !(0..=last).contains(&index) {
            index = (self.selected as isize).clamp(0, last);
            while (0..=last).contains(&index) && !is_item(index) {
                index -= step;
            }
        }
        if (0..=last).contains(&index) && is_item(index) {
            self.selected = index as usize;
        }
        self.scroll.scroll_to_item(self.selected, ScrollStrategy::Nearest);
    }

    fn select(&mut self, index: usize) {
        if !matches!(self.rows.get(index), Some(Row::Header(..)) | None) {
            self.selected = index;
            self.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
        }
    }

    fn switch_tab(&mut self, tab: TabKind, cx: &mut Context<Self>) {
        self.tab = tab;
        self.selected = 0;
        self.rebuild_rows();
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    // ----- Commands ------------------------------------------------------------------

    fn open_selected(&mut self, cx: &mut Context<Self>) {
        match self.rows.get(self.selected) {
            Some(Row::Task(i)) => {
                let line = self.tasks[*i].line;
                cx.emit(TodoEvent::OpenFile(todo::tasks_path(&self.tasks_dir), line));
            }
            Some(Row::Code(i)) => {
                let todo = &self.code[*i];
                cx.emit(TodoEvent::OpenFile(self.root.join(&todo.path), todo.line));
            }
            _ => {}
        }
    }

    fn selected_task(&self) -> Option<&TodoTask> {
        match self.rows.get(self.selected) {
            Some(Row::Task(i)) => self.tasks.get(*i),
            _ => None,
        }
    }

    /// Runs a change to TODO.md, then re-reads it.
    fn change_tasks(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&Path, Date) -> anyhow::Result<()>) {
        match change(&self.tasks_dir, self.today) {
            Ok(()) => self.message = None,
            Err(error) => self.message = Some((format!("{error:#}"), true)),
        }
        self.read_tasks();
        self.rebuild_rows();
        cx.notify();
    }

    fn toggle_task(&mut self, cx: &mut Context<Self>) {
        let Some(line) = self.selected_task().map(|task| task.line) else { return };
        self.change_tasks(cx, |root, today| todo::toggle_task(root, line, today));
    }

    fn submit_input(&mut self, cx: &mut Context<Self>) {
        let Some((purpose, input)) = self.input.take() else { return };
        let text = input.text().to_string();
        match purpose {
            InputFor::Filter => {
                self.filter = text;
                self.rebuild_rows();
            }
            InputFor::Add => {
                if text.trim().is_empty() {
                    return cx.notify();
                }
                self.change_tasks(cx, |root, today| todo::add_task(root, &text, today));
                if self.message.is_none() {
                    self.message = Some(("Task added".into(), false));
                }
            }
            InputFor::Edit(line) => {
                self.change_tasks(cx, |root, today| todo::edit_task(root, line, &text, today));
            }
        }
        cx.notify();
    }

    // ----- Keys ----------------------------------------------------------------------

    /// The filter applies as it's typed.
    fn input_changed(&mut self) {
        if let Some((InputFor::Filter, input)) = &self.input {
            self.filter = input.text().to_string();
            self.rebuild_rows();
        }
    }

    /// Ctrl+V (Cmd+V) while typing.
    fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, input)) = &mut self.input
            && input.paste(cx)
        {
            self.input_changed();
            cx.notify();
        }
    }

    /// Ctrl+C (Cmd+C) while typing: copies what's typed.
    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, input)) = &self.input {
            input.copy(cx);
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        if let Some((purpose, input)) = &mut self.input {
            match input.key(keystroke) {
                LineKey::Ignored => return,
                LineKey::Submit => self.submit_input(cx),
                LineKey::Cancel => {
                    if *purpose == InputFor::Filter {
                        self.filter.clear();
                        self.rebuild_rows();
                    }
                    self.input = None;
                }
                LineKey::Changed => self.input_changed(),
            }
            cx.stop_propagation();
            return cx.notify();
        }
        if modifiers.control || modifiers.platform || modifiers.alt {
            return;
        }
        let key = if keystroke.key.chars().count() > 1 {
            keystroke.key.as_str()
        } else {
            keystroke.key_char.as_deref().unwrap_or(keystroke.key.as_str())
        };
        cx.stop_propagation();

        if let Some(line) = self.confirm_delete.take() {
            if matches!(key, "y" | "enter") {
                self.change_tasks(cx, |root, _| todo::delete_task(root, line));
            }
            return cx.notify();
        }

        match key {
            "j" | "down" => self.move_selection(1),
            "k" | "up" => self.move_selection(-1),
            "pagedown" => self.move_selection(15),
            "pageup" => self.move_selection(-15),
            "g" | "home" => {
                self.selected = 0;
                self.move_selection(0);
            }
            "tab" => {
                let tab = if self.tab == TabKind::Tasks { TabKind::Code } else { TabKind::Tasks };
                return self.switch_tab(tab, cx);
            }
            "enter" | "o" => self.open_selected(cx),
            "a" => {
                if self.tab != TabKind::Tasks {
                    self.switch_tab(TabKind::Tasks, cx);
                }
                self.input = Some((InputFor::Add, LineInput::default()));
            }
            "e" => {
                if let Some(task) = self.selected_task() {
                    self.input = Some((InputFor::Edit(task.line), LineInput::new(todo::editable(task))));
                }
            }
            "x" | "space" => self.toggle_task(cx),
            "d" | "delete" => {
                if let Some(task) = self.selected_task() {
                    self.confirm_delete = Some(task.line);
                }
            }
            "/" => self.input = Some((InputFor::Filter, LineInput::new(self.filter.clone()))),
            "m" => {
                self.mine_only = !self.mine_only;
                self.rebuild_rows();
            }
            "h" => {
                self.hide_done = !self.hide_done;
                self.rebuild_rows();
            }
            "r" | "f5" => {
                self.read_tasks();
                self.scan_code(cx);
                self.rebuild_rows();
            }
            "escape" if !self.filter.is_empty() => {
                self.filter.clear();
                self.rebuild_rows();
            }
            "escape" | "q" => cx.emit(TodoEvent::Close),
            _ => {}
        }
        cx.notify();
    }

    // ----- Drawing -------------------------------------------------------------------

    fn render_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let open_tasks = self.tasks.iter().filter(|task| !task.done).count();
        let overdue_tasks = self
            .tasks
            .iter()
            .filter(|task| !task.done && Due::of(task.due, self.today) == Due::Overdue)
            .count();
        let tab = |id: &'static str, label: String, kind: TabKind| {
            let active = self.tab == kind;
            div()
                .id(id)
                .px_3()
                .h_full()
                .flex()
                .items_center()
                .cursor_pointer()
                .when(active, |tab| tab.bg(chrome::view_active()).text_color(chrome::text_on_accent()))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| this.switch_tab(kind, cx)))
        };
        let toggle = |id: &'static str, label: &'static str, on: bool| {
            button(id, format!("{} {label}", if on { "☑" } else { "☐" }))
        };
        div()
            .flex()
            .items_center()
            .gap_2()
            .flex_shrink_0()
            .h(chrome::TITLE_BAR_HEIGHT)
            .pr_2()
            .bg(chrome::bar_background())
            .text_color(chrome::bar_text())
            .child(div().px_2().font_weight(FontWeight::BOLD).child("TODO"))
            .child(tab(
                "todo-tab-tasks",
                if overdue_tasks > 0 {
                    format!("Tasks · {open_tasks} ({overdue_tasks} overdue)")
                } else {
                    format!("Tasks · {open_tasks}")
                },
                TabKind::Tasks,
            ))
            .child(tab(
                "todo-tab-code",
                format!("In the code · {}{}", self.code.len(), if self.scanning { " …" } else { "" }),
                TabKind::Code,
            ))
            .child(div().flex_1())
            .when(!self.filter.is_empty(), |bar| {
                bar.child(
                    button("todo-filter", format!("filter: {}  ×", self.filter)).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.filter.clear();
                            this.rebuild_rows();
                            cx.notify();
                        },
                    )),
                )
            })
            .when(self.tab == TabKind::Code, |bar| {
                bar.child(toggle("todo-mine", "Mine only (m)", self.mine_only).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.mine_only = !this.mine_only;
                        this.rebuild_rows();
                        cx.notify();
                    },
                )))
            })
            .when(self.tab == TabKind::Tasks, |bar| {
                bar.child(toggle("todo-hide-done", "Hide done (h)", self.hide_done).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.hide_done = !this.hide_done;
                        this.rebuild_rows();
                        cx.notify();
                    },
                )))
                .child(
                    button("todo-add", "+ Add task (a)")
                        .bg(chrome::accent())
                        .text_color(chrome::text_on_accent())
                        .on_click(cx.listener(|this, _, window, cx| {
                            window.focus(&this.focus_handle, cx);
                            this.input = Some((InputFor::Add, LineInput::default()));
                            cx.notify();
                        })),
                )
            })
            .child(button("todo-refresh", "Refresh (r)").on_click(cx.listener(|this, _, _, cx| {
                this.read_tasks();
                this.scan_code(cx);
                this.rebuild_rows();
                cx.notify();
            })))
            .into_any_element()
    }

    /// The input line, the delete question, the last message, or the keys.
    fn render_status(&self) -> AnyElement {
        if let Some((purpose, input)) = &self.input {
            let label = match purpose {
                InputFor::Add => "New task (due:fri, due:+3d, due:2026-12-20, #tag):",
                InputFor::Edit(_) => "Edit task:",
                InputFor::Filter => "Filter:",
            };
            return input_line(label, input);
        }
        let (text, color) = if let Some(line) = self.confirm_delete {
            let text = self.tasks.iter().find(|task| task.line == line).map_or("", |task| task.text.as_str());
            (format!("Delete \"{text}\"?  y / Enter: yes"), chrome::error_text())
        } else if let Some((text, is_error)) = &self.message {
            (text.clone(), if *is_error { chrome::error_text() } else { syntax_theme::added() })
        } else {
            let keys = match self.tab {
                TabKind::Tasks => "a add · x done · e edit · d delete · Enter open · / filter · h hide done · Tab code TODOs · q leave",
                TabKind::Code => "Enter open · m mine only · / filter · r rescan · Tab tasks · q leave",
            };
            (keys.to_string(), chrome::hint_text())
        };
        div()
            .flex_shrink_0()
            .px_3()
            .py_1()
            .border_b_1()
            .border_color(chrome::divider())
            .text_color(color)
            .child(text)
            .into_any_element()
    }

    fn due_label(&self, due: Option<Date>, done: bool) -> Option<(String, Rgba)> {
        let due = due?;
        if done {
            return Some((due.to_string(), chrome::hint_text()));
        }
        let color = match Due::of(Some(due), self.today) {
            Due::Overdue => syntax_theme::removed(),
            Due::Today => syntax_theme::modified(),
            Due::ThisWeek => chrome::accent(),
            _ => chrome::hint_text(),
        };
        Some((format!("{}  {}", todo::countdown(due, self.today), due), color))
    }

    fn render_rows(&mut self, range: std::ops::Range<usize>, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let focused = self.focus_handle.is_focused(window);
        let now = jiff::Timestamp::now().as_second();
        range
            .filter_map(|index| self.rows.get(index).map(|row| (index, *row)))
            .map(|(index, row)| {
                let selected = index == self.selected;
                let base = div()
                    .id(("todo-row", index))
                    .flex()
                    .items_center()
                    .gap_3()
                    .h(px(ROW_HEIGHT))
                    .px_3()
                    .whitespace_nowrap()
                    .when(selected, |row| {
                        row.bg(if focused { syntax_theme::selection() } else { syntax_theme::current_line() })
                    })
                    .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        window.focus(&this.focus_handle, cx);
                        this.select(index);
                        if event.click_count() == 2 {
                            this.open_selected(cx);
                        }
                        cx.notify();
                    }));
                match row {
                    Row::Header(title, count) => div()
                        .flex()
                        .items_end()
                        .h(px(ROW_HEIGHT))
                        .px_3()
                        .pb_1()
                        .font_weight(FontWeight::BOLD)
                        .text_color(if title == "Overdue" { syntax_theme::removed() } else { chrome::bar_text() })
                        .child(format!("{title} · {count}"))
                        .into_any_element(),
                    Row::Task(i) => {
                        let task = &self.tasks[i];
                        let due = self.due_label(task.due, task.done);
                        base.child(
                            div()
                                .id(("todo-check", index))
                                .cursor_pointer()
                                .text_color(if task.done { syntax_theme::added() } else { chrome::bar_text() })
                                .child(if task.done { "☑" } else { "☐" })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.select(index);
                                    this.toggle_task(cx);
                                })),
                        )
                        .child(
                            div()
                                .flex_1()
                                .truncate()
                                .text_color(if task.done { chrome::hint_text() } else { syntax_theme::text() })
                                .when(task.done, |text| text.line_through())
                                .child(task.text.clone()),
                        )
                        .when_some(due, |row, (text, color)| row.child(div().text_color(color).child(text)))
                        .when_some(task.done_on.filter(|_| task.done), |row, on| {
                            row.child(div().text_color(chrome::hint_text()).child(format!("done {on}")))
                        })
                        // Always there, so the column lines up (a task
                        // written by hand may have no date).
                        .child(
                            div()
                                .w(px(230.0))
                                .flex_shrink_0()
                                .truncate()
                                .text_color(chrome::hint_text())
                                .child(task.created.map_or_else(String::new, |created| {
                                    format!("added {created} · {}", todo::days_ago(created, self.today))
                                })),
                        )
                        .into_any_element()
                    }
                    Row::Code(i) => {
                        let todo = &self.code[i];
                        let due = self.due_label(todo.due, false);
                        let tag_color = match todo.tag.as_str() {
                            "FIXME" | "BUG" => syntax_theme::removed(),
                            "HACK" | "XXX" => syntax_theme::modified(),
                            _ => chrome::accent(),
                        };
                        let who = match (&todo.author, todo.time) {
                            (Some(author), Some(time)) => format!("{author} · {}", todo::age(now - time)),
                            _ => "not committed yet".to_string(),
                        };
                        base.child(div().w(px(48.0)).flex_shrink_0().font_weight(FontWeight::BOLD).text_color(tag_color).child(todo.tag.clone()))
                            .child(div().flex_1().truncate().text_color(syntax_theme::text()).child(todo.text.clone()))
                            .when_some(due, |row, (text, color)| row.child(div().text_color(color).child(text)))
                            .child(
                                div()
                                    .max_w(px(360.0))
                                    .truncate()
                                    .text_color(chrome::hint_text())
                                    .child(format!("{}:{}", todo.path, todo.line + 1)),
                            )
                            .child(div().w(px(200.0)).flex_shrink_0().truncate().text_color(chrome::hint_text()).child(who))
                            .into_any_element()
                    }
                }
            })
            .collect()
    }
}

impl Render for TodoView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let empty = if self.rows.is_empty() {
            let text = match (self.tab, self.scanning) {
                (_, _) if !self.filter.is_empty() => "Nothing matches the filter.".to_string(),
                (TabKind::Tasks, _) => format!(
                    "No tasks yet. Press a to add one. The list is the same in every project ({}).",
                    todo::tasks_path(&self.tasks_dir).display()
                ),
                (TabKind::Code, true) => "Scanning the code…".to_string(),
                (TabKind::Code, false) => "No TODO, FIXME, HACK, XXX or BUG comments in the code.".to_string(),
            };
            Some(div().p_4().text_color(chrome::hint_text()).child(text))
        } else {
            None
        };
        div()
            .key_context(crate::line_input::key_context(if self.input.is_some() { Some("TodoInput") } else { None }, "TodoList"))
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::copy))
            .flex()
            .flex_col()
            .size_full()
            .bg(chrome::window_background())
            .text_sm()
            .child(self.render_header(cx))
            .child(self.render_status())
            .children(empty)
            .child(
                uniform_list("todo-rows", self.rows.len(), cx.processor(Self::render_rows))
                    .track_scroll(&self.scroll)
                    .flex_1(),
            )
    }
}

/// Where the tasks are kept: next to the settings.
fn tasks_dir() -> PathBuf {
    dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("next-term")
}

/// The status line while typing: the label, the input, the keys.
fn input_line(label: &str, input: &LineInput) -> AnyElement {
    div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap_2()
        .px_3()
        .py_1()
        .border_b_1()
        .border_color(chrome::divider())
        .child(div().flex_shrink_0().text_color(chrome::view_active()).child(label.to_string()))
        .child(div().flex_1().min_w_0().overflow_hidden().child(input.render(syntax_theme::text())))
        .child(div().flex_shrink_0().text_color(chrome::hint_text()).child("Enter / Esc · Ctrl+V paste"))
        .into_any_element()
}

fn button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id.into())
        .flex_shrink_0()
        .px_2()
        .rounded_sm()
        .border_1()
        .border_color(chrome::divider())
        .bg(chrome::bar_background())
        .text_color(chrome::bar_text())
        .cursor_pointer()
        .child(label.into())
}
