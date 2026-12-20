//! The change peek, as VS Code's: a click on a git mark in the gutter
//! opens a box under the change showing what the lines were (red) and are
//! now (green), with:
//! - **Revert**: puts the committed lines back in the buffer (one undo
//!   step; save to keep it);
//! - **Stage**: saves the file and stages just this change (`git apply
//!   --cached`), ready to commit;
//! - **Commit…**: opens the Changes view to write the commit;
//! - ↑ / ↓: the previous / next change; × or Escape closes it.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _,
    Task, Window, anchored, deferred, div, point, px,
};
use nt_editor::{ChangeHunk, LineStatus};

use super::EditorView;
use crate::actions::ShowChanges;
use crate::chrome;
use crate::font::CellMetrics;
use crate::syntax_theme;

/// How many lines of each side the box shows before scrolling.
const MAX_ROWS: usize = 14;

/// An open peek.
pub(super) struct Peek {
    /// A buffer line of the change (the change is found again from it
    /// after every re-diff, so it follows edits).
    pub line: usize,
    /// Staging in the background.
    pub task: Option<Task<()>>,
    /// The last result (text, is_error).
    pub note: Option<(String, bool)>,
}

impl EditorView {
    /// Opens the peek on the change at buffer line `line`, if there is one.
    pub(super) fn open_peek(&mut self, line: usize, cx: &mut Context<Self>) {
        if self.line_changes.hunk_at(line).is_none() {
            return;
        }
        self.peek = Some(Peek { line, task: None, note: None });
        cx.notify();
    }

    pub(super) fn close_peek(&mut self, cx: &mut Context<Self>) {
        self.peek = None;
        cx.notify();
    }

    /// The change the peek is on: (index, of how many, the change).
    fn peek_hunk(&self) -> Option<(usize, usize, &ChangeHunk)> {
        let peek = self.peek.as_ref()?;
        let hunks = &self.line_changes.hunks;
        let index = self.line_changes.hunk_at(peek.line).or_else(|| {
            // The line moved (an edit above): the nearest change.
            hunks.iter().position(|hunk| hunk.new_start + hunk.new_len >= peek.line)
        })?;
        Some((index, hunks.len(), &hunks[index]))
    }

    /// Moves the peek to the next (or previous) change, scrolling to it.
    pub(super) fn step_peek(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some((index, count, _)) = self.peek_hunk() else { return };
        let next = if forward { (index + 1) % count } else { (index + count - 1) % count };
        let line = self.line_changes.hunks[next].new_start;
        if let Some(peek) = &mut self.peek {
            peek.line = line;
            peek.note = None;
        }
        self.scroll.scroll_to_item(line, gpui::ScrollStrategy::Center);
        cx.notify();
    }

    /// Puts the committed lines back.
    pub(super) fn revert_peek(&mut self, cx: &mut Context<Self>) {
        let Some((_, _, hunk)) = self.peek_hunk() else { return };
        let (start, count, lines) = (hunk.new_start, hunk.new_len, hunk.old_lines.clone());
        let Some(editor) = &mut self.editor else { return };
        editor.restore_lines(start, count, &lines);
        self.peek = None;
        self.after_edit(cx);
        self.notify_file("Change reverted (u / Ctrl+Z undoes it; save to keep it)".into(), false, cx);
    }

    /// Saves, then stages just this change.
    pub(super) fn stage_peek(&mut self, cx: &mut Context<Self>) {
        let Some((_, _, hunk)) = self.peek_hunk() else { return };
        // 1-based lines of the change (for a deletion: the line after it).
        let first = hunk.new_start + 1;
        let last = hunk.new_start + hunk.new_len.max(1);
        if self.editor.as_ref().is_some_and(|editor| editor.buffer().is_modified()) {
            self.save_file(cx);
        }
        let path = self.path.clone();
        let work = cx.background_executor().spawn(async move {
            let folder = path.parent().unwrap_or(&path);
            let repo = nt_git::Repository::discover(folder)
                .ok_or_else(|| anyhow::anyhow!("not in a git repository"))?;
            let relative = path
                .strip_prefix(repo.root())
                .map_err(|_| anyhow::anyhow!("outside the repository"))?
                .to_string_lossy()
                .replace('\\', "/");
            repo.stage_lines_of_file(&relative, first, last)
        });
        let task = cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |view, cx| {
                let toast = match &result {
                    Ok(_) => crate::toast::Toast::done("Change staged"),
                    Err(error) => crate::toast::Toast::failed(format!("Not staged: {error:#}")),
                };
                cx.emit(super::EditorViewEvent::Notify(toast));
                if let Some(peek) = &mut view.peek {
                    peek.task = None;
                    peek.note = Some(match result {
                        Ok(_) => ("Staged ✓ — Commit… writes the commit".into(), false),
                        Err(error) => (format!("{error:#}"), true),
                    });
                }
                cx.notify();
            });
        });
        if let Some(peek) = &mut self.peek {
            peek.task = Some(task);
            peek.note = Some(("Staging…".into(), false));
        }
        cx.notify();
    }

    /// The box, under the change, over the text.
    pub(super) fn render_peek(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (index, count, hunk) = self.peek_hunk()?;
        let editor = self.editor.as_ref()?;
        let metrics = CellMetrics::measure(&self.font, window);
        let gutter = self.gutter_width(metrics);
        // Under the change's last line, following the scroll.
        let scrolled = self.scroll.0.borrow().base_handle.offset().y;
        let below = hunk.new_start + hunk.new_len.max(1);
        let origin = self.origin.get();
        let position = point(origin.x + gutter, origin.y + scrolled + metrics.height * below as f32);

        let row = |sign: &str, text: String, added: bool| {
            let (background, color) = if added {
                (syntax_theme::added_background(), syntax_theme::added())
            } else {
                (syntax_theme::removed_background(), syntax_theme::removed())
            };
            div()
                .flex()
                .h(metrics.height)
                .whitespace_nowrap()
                .bg(background)
                .child(div().w(px(18.0)).flex_shrink_0().text_color(color).child(sign.to_string()))
                .child(div().text_color(syntax_theme::text()).child(text.replace('\t', "    ")))
        };
        let mut rows = div().flex().flex_col();
        for line in &hunk.old_lines {
            rows = rows.child(row("-", line.clone(), false));
        }
        for line in hunk.new_start..hunk.new_start + hunk.new_len {
            rows = rows.child(row("+", editor.buffer().line(line), true));
        }
        let shown_rows = (hunk.old_lines.len() + hunk.new_len).min(MAX_ROWS) as f32;

        let kind = match hunk.status() {
            LineStatus::Added => "added",
            LineStatus::Modified => "changed",
            LineStatus::Unchanged => "deleted",
        };
        let lines = hunk.new_len.max(hunk.old_lines.len());
        let title = format!(
            "Change {} of {count} · {lines} line{} {kind}",
            index + 1,
            if lines == 1 { "" } else { "s" }
        );
        let note = self.peek.as_ref().and_then(|peek| peek.note.clone());
        let busy = self.peek.as_ref().is_some_and(|peek| peek.task.is_some());

        let button = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .px_2()
                .rounded_sm()
                .cursor_pointer()
                .bg(chrome::divider())
                .hover(|style| style.bg(chrome::accent()).text_color(chrome::text_on_accent()))
                .child(label)
        };
        let toolbar = div()
            .flex()
            .items_center()
            .gap_1()
            .px_2()
            .py_1()
            .bg(chrome::bar_background())
            .text_color(chrome::bar_text())
            .border_b_1()
            .border_color(chrome::divider())
            .child(div().flex_1().truncate().child(title))
            .when_some(note, |bar, (text, is_error)| {
                bar.child(
                    div()
                        .px_2()
                        .text_color(if is_error { chrome::error_text() } else { syntax_theme::added() })
                        .child(text),
                )
            })
            .child(
                button("peek-revert", "↶ Revert")
                    .on_click(cx.listener(|this, _, _, cx| this.revert_peek(cx))),
            )
            .when(!busy, |bar| {
                bar.child(
                    button("peek-stage", "+ Stage")
                        .on_click(cx.listener(|this, _, _, cx| this.stage_peek(cx))),
                )
            })
            .child(button("peek-commit", "Commit…").on_click(|_, window, cx| {
                window.dispatch_action(Box::new(ShowChanges), cx);
            }))
            .child(
                button("peek-previous", "↑")
                    .on_click(cx.listener(|this, _, _, cx| this.step_peek(false, cx))),
            )
            .child(
                button("peek-next", "↓")
                    .on_click(cx.listener(|this, _, _, cx| this.step_peek(true, cx))),
            )
            .child(
                button("peek-close", "×").on_click(cx.listener(|this, _, _, cx| this.close_peek(cx))),
            );

        let width = (self.scroll.0.borrow().base_handle.bounds().size.width - gutter - px(24.0))
            .max(px(320.0));
        Some(
            deferred(
                anchored().position(position).snap_to_window_with_margin(px(4.0)).child(
                    div()
                        .id("change-peek")
                        .w(width)
                        .flex()
                        .flex_col()
                        .bg(chrome::window_background())
                        .border_1()
                        .border_color(chrome::accent())
                        .rounded_md()
                        .shadow_lg()
                        .overflow_hidden()
                        // Keep clicks in the box from reaching the text.
                        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(toolbar)
                        .child(
                            div()
                                .id("change-peek-rows")
                                .max_h(metrics.height * shown_rows + px(2.0))
                                .overflow_y_scroll()
                                .child(rows),
                        ),
                ),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }
}
