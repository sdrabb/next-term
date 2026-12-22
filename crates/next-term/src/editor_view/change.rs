//! A change since the last commit, shown in the text: a click on a git mark
//! in the gutter opens the lines as they were (red) right above the ones
//! that replaced them (green). The rest of the file moves down, so nothing
//! is covered; the new lines stay editable. In lines that were only edited,
//! the words that differ are marked stronger.
//!
//! The buttons beside it go to the previous / next change, and:
//! - **Revert**: puts the committed lines back in the buffer (one undo
//!   step; save to keep it);
//! - **Stage**: saves the file and stages just this change (`git apply
//!   --cached`), ready to commit.
//!
//! Another click on the mark, or Escape, closes it.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent, ParentElement as _, Pixels,
    StatefulInteractiveElement as _, Styled as _, Task, div, point, px,
};
use nt_editor::{ChangeHunk, ChangedWords};
use nt_syntax::{LineSpan, spans_by_line};

use super::rows::{Row, Rows};
use super::{EditorView, MARKER_WIDTH, styled_text};
use crate::chrome;
use crate::editor_line::{DisplayLine, layout_line};
use crate::font::CellMetrics;
use crate::icons::Icon;
use crate::syntax_theme;

/// Of a long deletion this many lines are shown at first, so that it
/// doesn't push the code off the screen...
const OLD_SHOWN: usize = 12;
/// ...unless it's hardly longer.
const OLD_MAX: usize = 16;

/// The buttons' size (the width is about: enough to keep off the text).
const BUTTONS_HEIGHT: f32 = 32.0;
const BUTTONS_WIDTH: f32 = 245.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Staging {
    No,
    Busy,
    Done,
}

/// The open change.
pub(super) struct OpenChange {
    /// Its lines in the git version: those stay where they are while the
    /// file is edited, so the change is found again by them.
    old_start: usize,
    old_len: usize,
    /// All of a long deletion is shown.
    all: bool,
    /// The buttons have rows of their own: beside the text there's no room.
    room: bool,
    /// The colours of the git version's lines, once worked out.
    spans: Vec<Vec<LineSpan>>,
    words: ChangedWords,
    staging: Staging,
    _highlight: Task<()>,
    _stage: Option<Task<()>>,
}

impl EditorView {
    // ----- Rows ---------------------------------------------------------------------

    /// Which rows show lines of the file, and which the open change's.
    pub(super) fn rows(&self) -> Rows {
        let (Some(change), Some((_, _, hunk))) = (&self.change, self.open_hunk()) else { return Rows::default() };
        let lines = self.editor.as_ref().map_or(0, |editor| editor.buffer().line_count());
        let old = hunk.old_lines.len();
        let more = old > OLD_MAX && !change.all;
        let row_height = f32::from(self.row_height);
        Rows {
            at: hunk.new_start.min(lines),
            room: if change.room { (BUTTONS_HEIGHT / row_height).ceil() as usize } else { 0 },
            old: if more { OLD_SHOWN } else { old },
            more,
        }
    }

    /// The change that's open: (index, of how many, the change).
    pub(super) fn open_hunk(&self) -> Option<(usize, usize, &ChangeHunk)> {
        let change = self.change.as_ref()?;
        let index = self.line_changes.hunk_of(change.old_start, change.old_len)?;
        Some((index, self.line_changes.hunks.len(), &self.line_changes.hunks[index]))
    }

    /// Whether a change is open and on screen.
    pub fn shows_change(&self) -> bool {
        self.change.is_some() && self.analyze.is_none() && self.diff_view.is_none()
    }

    /// Does `update`, which may add or remove rows, without moving the text
    /// on screen.
    pub(super) fn keep_place<R>(&mut self, update: impl FnOnce(&mut Self) -> R) -> R {
        let before = self.rows();
        let handle = self.scroll.0.borrow().base_handle.clone();
        let row_height = self.row_height;
        let top = (f32::from(-handle.offset().y) / f32::from(row_height)).max(0.0) as usize;
        let line = before.line_from(top);
        let result = update(self);
        let moved = self.rows().row_of(line) as f32 - before.row_of(line) as f32;
        if moved != 0.0 {
            let offset = handle.offset();
            handle.set_offset(point(offset.x, (offset.y - row_height * moved).min(px(0.0))));
        }
        result
    }

    // ----- Opening and closing --------------------------------------------------------

    /// A click on the git mark of line `line`: opens its change, or closes
    /// it.
    pub(super) fn toggle_change(&mut self, line: usize, cx: &mut Context<Self>) {
        let Some(index) = self.line_changes.hunk_at(line) else { return };
        if self.open_hunk().is_some_and(|(open, _, _)| open == index) {
            self.close_change(cx);
        } else {
            self.open_change(index, false, cx);
        }
    }

    pub(super) fn close_change(&mut self, cx: &mut Context<Self>) {
        if self.change.is_some() {
            self.keep_place(|this| this.change = None);
            cx.notify();
        }
    }

    /// Opens change `index` and scrolls so that it shows; `jump`: to a
    /// steady place, for going from one to the next.
    fn open_change(&mut self, index: usize, jump: bool, cx: &mut Context<Self>) {
        let Some(hunk) = self.line_changes.hunks.get(index) else { return };
        let (old_start, old_len) = (hunk.old_start, hunk.old_lines.len());
        // Going from change to change, the colours are the same.
        let spans = self.change.as_mut().map(|change| std::mem::take(&mut change.spans)).unwrap_or_default();
        let highlight = if spans.is_empty() { self.highlight_base(cx) } else { Task::ready(()) };
        self.keep_place(|this| {
            this.change = Some(OpenChange {
                old_start,
                old_len,
                all: false,
                room: false,
                spans,
                words: ChangedWords::default(),
                staging: Staging::No,
                _highlight: highlight,
                _stage: None,
            });
            this.compare_words();
            this.make_room();
        });
        self.scroll_to_change(jump);
        cx.notify();
    }

    /// Colours the git version, in the background.
    fn highlight_base(&self, cx: &mut Context<Self>) -> Task<()> {
        let (Some(base), Some(language)) = (self.git_base.clone(), self.language) else { return Task::ready(()) };
        let syntax = self.syntax.clone();
        let work = cx
            .background_executor()
            .spawn(async move { spans_by_line(&base, &syntax.highlight(language, &base)) });
        cx.spawn(async move |this, cx| {
            let spans = work.await;
            let _ = this.update(cx, |view, cx| {
                if let Some(change) = &mut view.change {
                    change.spans = spans;
                    cx.notify();
                }
            });
        })
    }

    fn compare_words(&mut self) {
        let (Some(editor), Some((_, _, hunk))) = (&self.editor, self.open_hunk()) else { return };
        let new: Vec<String> =
            (hunk.new_start..hunk.new_start + hunk.new_len).map(|line| editor.buffer().line(line)).collect();
        let words = ChangedWords::of(hunk, &new);
        if let Some(change) = &mut self.change {
            change.words = words;
        }
    }

    /// The changes were worked out again (the text was edited): the open
    /// one may be bigger, smaller, or gone.
    pub(super) fn follow_change(&mut self) {
        let Some((_, _, hunk)) = self.open_hunk() else {
            self.change = None;
            return;
        };
        let (old_start, old_len) = (hunk.old_start, hunk.old_lines.len());
        if let Some(change) = &mut self.change {
            (change.old_start, change.old_len) = (old_start, old_len);
            if change.staging == Staging::Done {
                change.staging = Staging::No;
            }
        }
        self.compare_words();
    }

    /// Gives the buttons rows of their own if they'd cover text where they
    /// are otherwise: at the right, over the change's top edge.
    pub(super) fn make_room(&mut self) {
        let (Some(change), Some(editor), Some((_, _, hunk))) = (&self.change, &self.editor, self.open_hunk()) else {
            return;
        };
        if change.room || self.cell_width <= 0.0 {
            return;
        }
        let row_height = f32::from(self.row_height);
        let half = (BUTTONS_HEIGHT / 2.0 / row_height).ceil() as usize;
        let buffer = editor.buffer();
        let start = hunk.new_start;
        let above = (start.saturating_sub(half)..start).map(|line| buffer.line(line));
        let below = hunk.old_lines.iter().cloned().chain((start..buffer.line_count()).map(|line| buffer.line(line)));
        let columns = above
            .chain(below.take(half))
            .map(|line| layout_line(&line, &[], None, None, false).column_of(usize::MAX))
            .max()
            .unwrap_or(0);
        let digits = if self.show_line_numbers { buffer.line_count().to_string().len().max(3) + 2 } else { 1 };
        let text = f32::from(MARKER_WIDTH) + (columns + digits) as f32 * self.cell_width;
        let free = self.area_width.get() - text - crate::scrollbar::WIDTH;
        if start < half || free < BUTTONS_WIDTH {
            self.keep_place(|this| {
                if let Some(change) = &mut this.change {
                    change.room = true;
                }
            });
        }
    }

    /// Scrolls to the open change: no more than needed, or with `jump`
    /// always to the same height, so that the buttons stay under the mouse.
    fn scroll_to_change(&self, jump: bool) {
        let Some((_, _, hunk)) = self.open_hunk() else { return };
        let rows = self.rows();
        let row_height = f32::from(self.row_height);
        let handle = self.scroll.0.borrow().base_handle.clone();
        let height = f32::from(handle.bounds().size.height);
        // With a line of what's around it.
        let top = rows.at.saturating_sub(1) as f32 * row_height;
        let bottom = (rows.at + rows.extra() + hunk.new_len + 1) as f32 * row_height;
        let scrolled = f32::from(-handle.offset().y);
        let wanted = if jump {
            (top - height / 3.0).max(bottom - height).min(top)
        } else {
            scrolled.max(bottom - height).min(top)
        };
        handle.set_offset(point(handle.offset().x, px(-wanted.max(0.0))));
    }

    // ----- Commands -------------------------------------------------------------------

    /// Goes to the next (or previous) change.
    fn step_change(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some((index, count, _)) = self.open_hunk() else { return };
        let next = if forward { (index + 1) % count } else { (index + count - 1) % count };
        self.open_change(next, true, cx);
    }

    /// Puts the committed lines back.
    fn revert_change(&mut self, cx: &mut Context<Self>) {
        let Some((_, _, hunk)) = self.open_hunk() else { return };
        let (start, count, lines) = (hunk.new_start, hunk.new_len, hunk.old_lines.clone());
        self.close_change(cx);
        let Some(editor) = &mut self.editor else { return };
        editor.restore_lines(start, count, &lines);
        self.after_edit(cx);
        self.notify_file("Change reverted (u / Ctrl+Z undoes it; save to keep it)".into(), false, cx);
    }

    /// Saves, then stages just this change.
    fn stage_change(&mut self, cx: &mut Context<Self>) {
        let Some((_, _, hunk)) = self.open_hunk() else { return };
        // 1-based lines of the change (for a deletion: the line after it).
        let first = hunk.new_start + 1;
        let last = hunk.new_start + hunk.new_len.max(1);
        if self.editor.as_ref().is_some_and(|editor| editor.buffer().is_modified()) {
            self.save_file(cx);
            // Not saved (it changed on disk too): what's there isn't this.
            if self.editor.as_ref().is_some_and(|editor| editor.buffer().is_modified()) {
                return;
            }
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
                if let Some(change) = &mut view.change {
                    change.staging = if result.is_ok() { Staging::Done } else { Staging::No };
                }
                cx.notify();
            });
        });
        if let Some(change) = &mut self.change {
            change._stage = Some(task);
            change.staging = Staging::Busy;
        }
        cx.notify();
    }

    // ----- Drawing --------------------------------------------------------------------

    /// If line `line` is one of the open change's: its changed words.
    pub(super) fn changed_words(&self, line: usize) -> Option<&[std::ops::Range<usize>]> {
        let (_, _, hunk) = self.open_hunk()?;
        let index = line.checked_sub(hunk.new_start).filter(|index| *index < hunk.new_len)?;
        Some(self.change.as_ref()?.words.new.get(index).map(Vec::as_slice).unwrap_or(&[]))
    }

    /// A row that isn't a line of the file.
    pub(super) fn render_change_row(
        &self,
        row: Row,
        metrics: CellMetrics,
        gutter: Pixels,
        shift: Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let element = div()
            .flex()
            .w_full()
            .h(metrics.height)
            .line_height(metrics.height)
            .whitespace_nowrap();
        let (Some(change), Some((_, _, hunk))) = (&self.change, self.open_hunk()) else {
            return element.into_any_element();
        };
        if row == Row::Room {
            return element.into_any_element();
        }
        let mark = div()
            .w(gutter)
            .flex_shrink_0()
            .h_full()
            .child(div().w(px(3.0)).h_full().bg(syntax_theme::removed()))
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    window.focus(&this.focus_handle, cx);
                    this.close_change(cx);
                }),
            );
        let element = element.bg(syntax_theme::removed_background()).child(mark);
        let Row::Old(index) = row else {
            let hidden = hunk.old_lines.len() - OLD_SHOWN;
            return element
                .child(div().text_color(syntax_theme::text()).child(format!("Show {hidden} more lines")))
                .id("change-more")
                .cursor_pointer()
                .hover(|row| row.bg(chrome::divider()))
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(change) = &mut this.change {
                        change.all = true;
                    }
                    cx.notify();
                }))
                .into_any_element();
        };
        let text = hunk.old_lines.get(index).map(String::as_str).unwrap_or_default();
        let spans = change.spans.get(hunk.old_start + index).map(Vec::as_slice).unwrap_or(&[]);
        let mut layout = layout_line(text, spans, None, None, self.show_whitespace);
        let (version, widest) = self.widest.get();
        self.widest.set((version, widest.max(layout.column_of(usize::MAX))));
        let words = change.words.old.get(index).map(Vec::as_slice).unwrap_or(&[]);
        layout.brighten_comments(words);
        element
            .child(
                div()
                    .relative()
                    .flex_1()
                    .h_full()
                    .overflow_hidden()
                    .children(word_marks(&layout, words, syntax_theme::removed(), metrics, shift))
                    .child(div().ml(-shift).child(styled_text(&layout))),
            )
            .into_any_element()
    }

    /// The buttons, at the right, over the change's top edge.
    pub(super) fn render_change_buttons(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.shows_change() {
            return None;
        }
        let change = self.change.as_ref()?;
        let (index, count, _) = self.open_hunk()?;
        let rows = self.rows();
        let row_height = f32::from(self.row_height);
        let edge = f32::from(self.scroll.0.borrow().base_handle.offset().y) + rows.at as f32 * row_height;
        let top = if change.room {
            edge + (rows.room as f32 * row_height - BUTTONS_HEIGHT) / 2.0
        } else {
            edge - BUTTONS_HEIGHT / 2.0
        };
        let arrow = |id: &'static str, icon: Icon| {
            div()
                .id(id)
                .flex()
                .items_center()
                .justify_center()
                .size(px(24.0))
                .rounded_md()
                .bg(chrome::divider())
                .cursor_pointer()
                .hover(|button| button.opacity(0.85))
                .child(icon.draw_sized(chrome::text(), 12.0))
        };
        let stage = match change.staging {
            Staging::No => chrome::button("change-stage", "Stage")
                .on_click(cx.listener(|this, _, _, cx| this.stage_change(cx))),
            Staging::Busy => chrome::disabled_button("change-stage", "Staging…"),
            Staging::Done => chrome::disabled_button("change-stage", "Staged"),
        };
        Some(
            div()
                .absolute()
                .top(px(top))
                .right(px(crate::scrollbar::WIDTH + 8.0))
                .h(px(BUTTONS_HEIGHT))
                .flex()
                .items_center()
                .gap_1()
                .px_1()
                .rounded_md()
                .bg(chrome::bar_background())
                .shadow_md()
                .occlude()
                // Clicks between the buttons aren't clicks in the text.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .font_family(".SystemUIFont")
                .text_xs()
                .child(div().px_1p5().text_color(chrome::bar_text()).child(format!("{} of {count}", index + 1)))
                .when(count > 1, |buttons| {
                    buttons
                        .child(
                            arrow("change-previous", Icon::ChevronUp)
                                .on_click(cx.listener(|this, _, _, cx| this.step_change(false, cx))),
                        )
                        .child(
                            arrow("change-next", Icon::ChevronDown)
                                .on_click(cx.listener(|this, _, _, cx| this.step_change(true, cx))),
                        )
                })
                .child(
                    chrome::button("change-revert", "Revert")
                        .h(px(24.0))
                        .on_click(cx.listener(|this, _, _, cx| this.revert_change(cx))),
                )
                .child(stage.h(px(24.0)))
                .into_any_element(),
        )
    }
}

/// A stronger ground under the changed words of a line.
pub(super) fn word_marks(
    layout: &DisplayLine,
    words: &[std::ops::Range<usize>],
    color: gpui::Rgba,
    metrics: CellMetrics,
    shift: Pixels,
) -> Vec<gpui::Div> {
    let color = gpui::Rgba { a: 0.32, ..color };
    words
        .iter()
        .map(|word| {
            let (start, end) = (layout.column_of(word.start), layout.column_of(word.end));
            div()
                .absolute()
                .top_0()
                .h_full()
                .left(metrics.width * start as f32 - shift)
                .w(metrics.width * (end - start) as f32)
                .rounded_sm()
                .bg(color)
        })
        .collect()
}
