//! Showing the TODO view (your tasks and the project's code TODOs; see
//! `todo_view.rs`).
//!
//! Like Changes and History, it fills the window below the bar while
//! shown, and leaving it returns to the Terminals or Code view.

use gpui::{Context, Entity, Focusable as _, Window};
use nt_editor::Position;

use super::Workspace;
use crate::actions::ShowTodo;
use crate::todo_view::{TodoEvent, TodoView};

impl Workspace {
    /// F12 / Alt+4 / `SPC t t` / the bar: shows the TODO view, or leaves it.
    pub(super) fn toggle_todo(&mut self, _: &ShowTodo, window: &mut Window, cx: &mut Context<Self>) {
        if self.showing_todo {
            self.hide_changes(window, cx);
        } else {
            self.show_todo(window, cx);
        }
    }

    /// Shows the TODO view; its code TODOs are those of the repository you're
    /// working in (or the project folder).
    pub(super) fn show_todo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.in_full_view() {
            self.hide_changes(window, cx);
        }
        let root = self.working_repository(cx);
        self.showing_todo = true;
        self.todo.update(cx, |todo, cx| {
            todo.set_root(&root, cx);
            todo.set_visible(true, cx);
        });
        window.focus(&self.todo.focus_handle(cx), cx);
        window.set_window_title("TODO");
        cx.notify();
    }

    /// Marks the TODO view hidden (without moving the focus).
    pub(super) fn leave_todo(&mut self, cx: &mut Context<Self>) {
        if self.showing_todo {
            self.showing_todo = false;
            self.todo.update(cx, |todo, cx| todo.set_visible(false, cx));
        }
    }

    /// Requests from the TODO view.
    pub(super) fn on_todo_event(
        &mut self,
        _: &Entity<TodoView>,
        event: &TodoEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            TodoEvent::OpenFile(path, line) => {
                self.hide_changes(window, cx);
                if let Some(editor) = self.open_file(path.clone(), window, cx) {
                    let line = *line;
                    editor.update(cx, |editor, cx| editor.go_to(Position::new(line, 0), cx));
                }
            }
            TodoEvent::Close => self.hide_changes(window, cx),
        }
    }
}
