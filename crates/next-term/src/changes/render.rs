//! Drawing the Changes view: header, file lists, diff, commit box.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, ClickEvent, Context, DragMoveEvent, ElementId, FontWeight, InteractiveElement as _, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, anchored, deferred, div, point, px,
    uniform_list,
};
use nt_git::{ChangeKind, FileDiff, FileEntry, LineKind};

use super::{ChangesView, DiffAction, Focus, Remote, Selection};
use crate::{chrome, syntax_theme};

/// Default width of the file lists column.
pub(super) const LIST_WIDTH: f32 = 340.0;
/// Default height of the commit area at the bottom.
pub(super) const COMMIT_HEIGHT: f32 = 130.0;
/// The smallest the lists and the commit area can be dragged to.
const LIST_MIN_WIDTH: f32 = 160.0;
const COMMIT_MIN_HEIGHT: f32 = 70.0;
/// How much room dragging them bigger leaves for the diff.
const DIFF_MIN_WIDTH: f32 = 200.0;
const DIFF_MIN_HEIGHT: f32 = 120.0;
/// Thickness of the invisible strip over an edge that can be dragged.
const HANDLE_SIZE: f32 = 6.0;

/// What's dragged when the lists' right edge is dragged.
struct ListResize;
/// What's dragged when the commit area's top edge is dragged.
struct CommitResize;
/// What's dragged when the line between the two lists is dragged.
struct ListsResize;
/// Height of one diff row.
const DIFF_ROW_HEIGHT: f32 = 20.0;

// ----- Diff rows: each hunk's header, then its lines ----------------------------------

/// The diff row where hunk `index`'s header is.
pub(super) fn hunk_row(diff: &FileDiff, index: usize) -> Option<usize> {
    (index < diff.hunks.len()).then(|| {
        diff.hunks[..index]
            .iter()
            .map(|hunk| hunk.lines.len() + 1)
            .sum()
    })
}

/// What diff row `row` is: (hunk, None) for a hunk's header, (hunk,
/// Some(line)) for one of its lines.
pub(super) fn row_at(diff: &FileDiff, mut row: usize) -> Option<(usize, Option<usize>)> {
    for (index, hunk) in diff.hunks.iter().enumerate() {
        if row == 0 {
            return Some((index, None));
        }
        if row <= hunk.lines.len() {
            return Some((index, Some(row - 1)));
        }
        row -= hunk.lines.len() + 1;
    }
    None
}

/// Number of diff rows.
pub(super) fn diff_row_count(diff: &FileDiff) -> usize {
    diff.hunks.iter().map(|hunk| hunk.lines.len() + 1).sum()
}

// ----- Small pieces ------------------------------------------------------------------

/// The colour of a change letter.
fn kind_color(kind: ChangeKind) -> gpui::Rgba {
    match kind {
        ChangeKind::Added | ChangeKind::Untracked => syntax_theme::added(),
        ChangeKind::Deleted | ChangeKind::Conflicted => syntax_theme::removed(),
        _ => syntax_theme::modified(),
    }
}

/// A small clickable text button.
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

/// "1 line" / "3 lines".
fn plural(count: usize, word: &str) -> String {
    format!("{count} {word}{}", if count == 1 { "" } else { "s" })
}

impl ChangesView {
    /// The line at the top: branch, ahead / behind, remote buttons.
    fn render_header(&self, cx: &mut Context<Self>) -> AnyElement {
        // Which repository: its folder's name (click: switch), and branch.
        let repo_name = |path: &std::path::Path| {
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string())
        };
        let shown_folder = self.repo.as_ref().map(|repo| repo.root().to_path_buf());
        let repo_label = match &shown_folder {
            Some(root) => format!("{} ▾", repo_name(root)),
            None if self.refresh_task.is_some() => "loading… ▾".to_string(),
            None => format!("{} (no git) ▾", repo_name(&self.folder)),
        };
        let title = match &self.repo {
            Some(_) if !self.branch.is_empty() => format!("on {}", self.branch),
            _ => String::new(),
        };
        let menu = self.repo_menu.then(|| self.render_repo_menu(cx));
        // ↑ commits to push, ↓ commits to pull (as of the last fetch).
        let tracking = match self.ahead_behind {
            Some((ahead, behind)) => format!("↑{ahead} ↓{behind}"),
            None if self.repo.is_some() => "no upstream".to_string(),
            None => String::new(),
        };
        let remote_button = |id: &'static str, label: &'static str, remote: Remote| {
            button(id, label).on_click(cx.listener(move |this, _, _, cx| this.remote(remote, cx)))
        };
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .flex_shrink_0()
            .h(chrome::TITLE_BAR_HEIGHT)
            .px_2()
            .bg(chrome::bar_background())
            .text_color(chrome::bar_text())
            .child(div().text_color(chrome::hint_text()).child("Changes"))
            .child(
                div()
                    .id("changes-repo")
                    .px_1()
                    .rounded_sm()
                    .font_weight(FontWeight::BOLD)
                    .cursor_pointer()
                    .hover(|style| style.bg(chrome::divider()))
                    .child(repo_label)
                    .tooltip({
                        let path = shown_folder.clone().unwrap_or_else(|| self.folder.clone());
                        move |_, cx| {
                            cx.new(|_| PathTip(path.display().to_string()))
                                .into()
                        }
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.repo_menu = !this.repo_menu;
                        cx.notify();
                    })),
            )
            .child(div().font_weight(FontWeight::BOLD).child(title))
            .children(menu)
            .child(div().text_color(chrome::hint_text()).child(tracking))
            .child(div().flex_1())
            .child(div().text_color(chrome::hint_text()).child(
                "s stage · d discard · Tab diff · v lines · c message · f/F/P fetch/pull/push · q leave",
            ))
            .when(self.repo.is_some(), |header| {
                header
                    .child(remote_button("changes-fetch", "Fetch", Remote::Fetch))
                    .child(remote_button("changes-pull", "Pull", Remote::Pull))
                    .child(remote_button("changes-push", "Push", Remote::Push))
                    .child(
                        remote_button("changes-force-push", "Force push…", Remote::ForcePush)
                            .text_color(syntax_theme::removed()),
                    )
            })
            .child(
                button("changes-refresh", "Refresh")
                    .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
            )
            .into_any_element()
    }

    /// The menu of repositories to switch to, under the header's name.
    fn render_repo_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let current = self.repo.as_ref().map(|repo| repo.root().to_path_buf());
        let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
        let mut list = div()
            .id("changes-repo-menu")
            .flex()
            .flex_col()
            .py_1()
            .min_w(px(360.0))
            .bg(chrome::bar_background())
            .text_color(chrome::bar_text())
            .border_1()
            .border_color(chrome::divider())
            .rounded_md()
            .shadow_lg()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.repo_menu = false;
                cx.notify();
            }))
            .child(
                div()
                    .px_3()
                    .pb_1()
                    .text_xs()
                    .text_color(chrome::hint_text())
                    .child("Show the changes of (R):"),
            );
        if self.candidates.is_empty() {
            list = list.child(div().px_3().text_color(chrome::hint_text()).child("No other repositories open"));
        }
        for (index, path) in self.candidates.iter().enumerate() {
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string());
            let shown_path = match &home {
                Some(home) => match path.strip_prefix(home) {
                    Ok(rest) => format!("~/{}", rest.display()),
                    Err(_) => path.display().to_string(),
                },
                None => path.display().to_string(),
            };
            let is_current = current.as_ref() == Some(path);
            let target = path.clone();
            list = list.child(
                div()
                    .id(("changes-repo-item", index))
                    .flex()
                    .gap_3()
                    .px_3()
                    .py(px(2.0))
                    .cursor_pointer()
                    .hover(|style| style.bg(chrome::divider()))
                    .when(is_current, |item| item.text_color(chrome::accent()))
                    .child(div().w(px(12.0)).child(if is_current { "●" } else { "" }))
                    .child(div().font_weight(FontWeight::BOLD).child(name))
                    .child(div().text_color(chrome::hint_text()).truncate().child(shown_path))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.repo_menu = false;
                        this.set_folder(&target, cx);
                        cx.notify();
                    })),
            );
        }
        deferred(
            anchored()
                .position(point(px(8.0), chrome::TITLE_BAR_HEIGHT * 2.0))
                .snap_to_window_with_margin(px(8.0))
                .child(list),
        )
        .with_priority(2)
        .into_any_element()
    }

    /// The question waiting for a yes, with its buttons.
    fn render_question(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let question = self.question.as_ref()?;
        Some(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .flex_shrink_0()
                .px_2()
                .py_1()
                .bg(syntax_theme::removed_background())
                .border_b_1()
                .border_color(syntax_theme::removed())
                .child(
                    div()
                        .flex_1()
                        .text_color(syntax_theme::text())
                        .child(question.text.clone()),
                )
                .child(
                    button("question-yes", "Yes (y)")
                        .text_color(syntax_theme::removed())
                        .on_click(cx.listener(|this, _, _, cx| this.answer(true, cx))),
                )
                .child(
                    button("question-no", "No (Esc)")
                        .on_click(cx.listener(|this, _, _, cx| this.answer(false, cx))),
                )
                .into_any_element(),
        )
    }

    /// One of the two file lists, with its header.
    fn render_list(&self, staged: bool, list_focused: bool, cx: &mut Context<Self>) -> AnyElement {
        let entries: &[FileEntry] = if staged {
            &self.status.staged
        } else {
            &self.status.unstaged
        };
        let (title, action_label) = if staged {
            ("Staged", "Unstage all")
        } else {
            ("Unstaged", "Stage all")
        };
        let header = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .px_2()
            .py_1()
            .bg(chrome::bar_background())
            .text_color(chrome::bar_text())
            .child(
                div()
                    .flex_1()
                    .font_weight(FontWeight::BOLD)
                    .child(format!("{title} ({})", entries.len())),
            )
            .when(!entries.is_empty(), |header| {
                header.child(
                    button(
                        if staged { "unstage-all" } else { "stage-all" },
                        action_label,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.all_files(!staged, cx))),
                )
            });

        let mut list = div()
            .id(if staged {
                "staged-list"
            } else {
                "unstaged-list"
            })
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        let offset = if staged {
            self.status.unstaged.len()
        } else {
            0
        };
        for (index, entry) in entries.iter().enumerate() {
            let row = offset + index;
            let is_selected = self.selection.as_ref()
                == Some(&Selection {
                    staged,
                    path: entry.path.clone(),
                });
            let background = match (is_selected, list_focused) {
                (true, true) => Some(chrome::accent()),
                (true, false) => Some(chrome::divider()),
                (false, _) => None,
            };
            let text = if is_selected && list_focused {
                chrome::text_on_accent()
            } else {
                syntax_theme::text()
            };
            let label = match &entry.old_path {
                Some(old) => format!("{old} → {}", entry.path),
                None => entry.path.clone(),
            };
            list = list.child(
                div()
                    .id(ElementId::Name(format!("{title}-{index}").into()))
                    .flex()
                    .flex_row()
                    .gap_2()
                    .px_2()
                    .whitespace_nowrap()
                    .when_some(background, |row, color| row.bg(color))
                    .text_color(text)
                    .child(
                        div()
                            .w(px(12.0))
                            .flex_shrink_0()
                            .text_color(if is_selected && list_focused {
                                text
                            } else {
                                kind_color(entry.kind)
                            })
                            .child(entry.kind.letter().to_string()),
                    )
                    .child(div().truncate().child(label))
                    // Click: select; double-click: stage / unstage.
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            window.focus(&this.focus_handle, cx);
                            this.select_row(row, cx);
                            if event.click_count == 2 {
                                this.toggle_selected_file(cx);
                            }
                        }),
                    ),
            );
        }
        let share = if staged { 1.0 - self.unstaged_share } else { self.unstaged_share };
        div()
            .flex()
            .flex_col()
            .flex_grow(share)
            .flex_basis(px(0.0))
            .min_h_0()
            .child(header)
            .child(list)
            .into_any_element()
    }

    /// The line between the Unstaged and Staged lists, with a strip over
    /// it to drag; double-click: half each.
    fn render_lists_handle(&self, cx: &mut Context<Self>) -> AnyElement {
        let handle = div()
            .id("changes-lists-resize")
            .absolute()
            .left_0()
            .right_0()
            .top(px(-HANDLE_SIZE / 2.0))
            .h(px(HANDLE_SIZE))
            .cursor_row_resize()
            .on_drag(ListsResize, |_, _, _, cx| {
                cx.stop_propagation();
                cx.new(|_| gpui::Empty)
            })
            .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                if event.click_count() == 2 {
                    this.unstaged_share = 0.5;
                    cx.notify();
                }
            }));
        div()
            .flex_shrink_0()
            .relative()
            .h(px(1.0))
            .w_full()
            .bg(chrome::divider())
            .child(gpui::deferred(handle))
            .into_any_element()
    }

    /// The buttons above the diff, for the shown file and its lines.
    fn render_diff_toolbar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let shown = self.shown.as_ref()?;
        let staged = shown.selection.staged;
        // What `s` and `d` would act on: the selected lines, or the hunk.
        let target = match self.selected_lines() {
            Some(lines) => plural(lines.iter().map(|(_, lines)| lines.len()).sum(), "line"),
            None => "hunk".to_string(),
        };
        let toggle_label = match (shown.untracked, staged) {
            (true, _) => "Stage file (s)".to_string(),
            (false, false) => format!("Stage {target} (s)"),
            (false, true) => format!("Unstage {target} (s)"),
        };
        let file_label = match (shown.untracked, staged) {
            (true, _) => "Delete file",
            (false, false) => "Discard file",
            (false, true) => "Reset file to HEAD",
        };
        let can_discard_lines = !staged && !shown.untracked && !shown.diff.is_empty();
        Some(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .flex_shrink_0()
                .px_2()
                .py_1()
                .border_b_1()
                .border_color(chrome::divider())
                .bg(chrome::bar_background())
                .child(
                    div()
                        .flex_1()
                        .truncate()
                        .text_color(chrome::bar_text())
                        .child(shown.selection.path.clone()),
                )
                .child(
                    div()
                        .text_color(chrome::hint_text())
                        .child("v select lines · ] [ hunks · double-click: edit"),
                )
                .child(
                    button("diff-open", "Open in Code (o)")
                        .bg(chrome::accent())
                        .text_color(chrome::text_on_accent())
                        .on_click(cx.listener(|this, _, _, cx| this.open_selected(cx))),
                )
                .when(!shown.diff.is_empty(), |bar| {
                    bar.child(button("diff-toggle", toggle_label).on_click(
                        cx.listener(|this, _, _, cx| this.act_on_diff(DiffAction::Toggle, cx)),
                    ))
                })
                .when(can_discard_lines, |bar| {
                    bar.child(
                        button("diff-discard", format!("Discard {target} (d)")).on_click(
                            cx.listener(|this, _, _, cx| this.act_on_diff(DiffAction::Discard, cx)),
                        ),
                    )
                })
                .child(
                    button("diff-file", file_label)
                        .text_color(syntax_theme::removed())
                        .on_click(cx.listener(|this, _, _, cx| this.discard_selected_file(cx))),
                )
                .into_any_element(),
        )
    }

    /// The diff of the selected file, or a note when there's none.
    fn render_diff(&self, diff_focused: bool, cx: &mut Context<Self>) -> AnyElement {
        let note = |text: String| {
            div()
                .p_3()
                .text_color(chrome::hint_text())
                .child(text)
                .into_any_element()
        };
        let Some(shown) = &self.shown else {
            return note(if self.repo.is_none() {
                format!("{} is not in a git repository.", self.folder.display())
            } else if self.status.is_clean() {
                "No changes: the working tree is clean.".to_string()
            } else {
                "Select a file to see its changes.".to_string()
            });
        };
        let body = if shown.diff.binary {
            note("Binary file: no text diff to show.".into())
        } else if shown.diff.is_empty() {
            note("No differences to show.".into())
        } else {
            let rows = diff_row_count(&shown.diff);
            uniform_list(
                "changes-diff",
                rows,
                cx.processor(
                    move |this: &mut Self, range: std::ops::Range<usize>, _, cx| {
                        this.render_diff_rows(range, diff_focused, cx)
                    },
                ),
            )
            .track_scroll(&self.diff_scroll)
            .flex_1()
            .into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .size_full()
            .children(self.render_diff_toolbar(cx))
            .child(body)
            .into_any_element()
    }

    /// Diff rows `range`: hunk headers (with their button) and lines. The
    /// cursor row and the selected rows are highlighted; the mouse moves the
    /// cursor (click), and selects (Shift+click, drag).
    fn render_diff_rows(
        &mut self,
        range: std::ops::Range<usize>,
        diff_focused: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(shown) = &self.shown else {
            return Vec::new();
        };
        let staged = shown.selection.staged;
        let untracked = shown.untracked;
        let row_height = px(DIFF_ROW_HEIGHT);
        let selected = self.selected_rows();
        let cursor_hunk = self.cursor_hunk();
        range
            .filter_map(|row| Some((row, row_at(&shown.diff, row)?)))
            .map(|(row, (hunk_index, line))| {
                let hunk = &shown.diff.hunks[hunk_index];
                let is_cursor = diff_focused && row == self.cursor;
                let is_selected = selected.as_ref().is_some_and(|rows| rows.contains(&row));
                // Mouse: click moves the cursor, Shift+click or a drag
                // selects lines.
                let mouse = |element: gpui::Div| {
                    element
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                                window.focus(&this.focus_handle, cx);
                                this.focus = Focus::Diff;
                                // Double-click: edit the file there.
                                if event.click_count == 2 && !event.modifiers.shift {
                                    this.move_cursor(row, false);
                                    this.dragging = false;
                                    this.open_selected(cx);
                                    return;
                                }
                                this.move_cursor(row, event.modifiers.shift);
                                this.dragging = true;
                                cx.notify();
                            }),
                        )
                        .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                            if this.dragging
                                && event.pressed_button == Some(MouseButton::Left)
                                && row != this.cursor
                            {
                                this.move_cursor(row, true);
                                cx.notify();
                            }
                        }))
                };
                let Some(line) = line.and_then(|line| hunk.lines.get(line)) else {
                    // The hunk's header, with its stage / unstage button.
                    let picked = diff_focused && cursor_hunk == Some(hunk_index);
                    let label = match (untracked, staged) {
                        (true, _) => "Stage file",
                        (false, false) => "Stage hunk",
                        (false, true) => "Unstage hunk",
                    };
                    return mouse(div())
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .h(row_height)
                        .px_2()
                        .bg(if picked {
                            chrome::accent()
                        } else {
                            chrome::bar_background()
                        })
                        .text_color(if picked {
                            chrome::text_on_accent()
                        } else {
                            chrome::hint_text()
                        })
                        .child(div().flex_1().truncate().child(hunk.header.clone()))
                        .child(button(("hunk", row), label).on_click(cx.listener(
                            move |this, _, window, cx| {
                                window.focus(&this.focus_handle, cx);
                                this.focus = Focus::Diff;
                                // The whole hunk: cursor on it, nothing selected.
                                this.move_cursor(row, false);
                                this.act_on_diff(DiffAction::Toggle, cx);
                            },
                        )))
                        .into_any_element();
                };
                let (sign, change_background, sign_color) = match line.kind {
                    LineKind::Added => (
                        "+",
                        Some(syntax_theme::added_background()),
                        syntax_theme::added(),
                    ),
                    LineKind::Removed => (
                        "-",
                        Some(syntax_theme::removed_background()),
                        syntax_theme::removed(),
                    ),
                    LineKind::Context | LineKind::NoNewline => {
                        (" ", None, syntax_theme::line_number())
                    }
                };
                let background = if is_selected {
                    Some(syntax_theme::selection())
                } else if is_cursor {
                    Some(syntax_theme::current_line())
                } else {
                    change_background
                };
                let number =
                    |n: Option<usize>| n.map_or("     ".to_string(), |n| format!("{n:>5}"));
                mouse(div())
                    .flex()
                    .flex_row()
                    .h(row_height)
                    .whitespace_nowrap()
                    .when_some(background, |row, color| row.bg(color))
                    // The cursor: a bar on the left edge.
                    .border_l_2()
                    .border_color(if is_cursor {
                        chrome::accent()
                    } else {
                        gpui::transparent_black().into()
                    })
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_color(syntax_theme::line_number())
                            .child(format!(
                                "{} {} ",
                                number(line.old_line),
                                number(line.new_line)
                            )),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_color(sign_color)
                            .child(format!("{sign} ")),
                    )
                    .child(
                        div()
                            .text_color(if line.kind == LineKind::NoNewline {
                                chrome::hint_text()
                            } else {
                                syntax_theme::text()
                            })
                            // Tabs as spaces, so columns line up.
                            .child(line.text.replace('\t', "    ")),
                    )
                    .into_any_element()
            })
            .collect()
    }

    /// The commit box, Amend and Commit, and the last message.
    fn render_commit_area(&self, cx: &mut Context<Self>) -> AnyElement {
        let staged = self.status.staged.len();
        let message = self.message.as_ref().map(|(text, is_error)| {
            div()
                .text_color(if *is_error {
                    chrome::error_text()
                } else {
                    syntax_theme::added()
                })
                .truncate()
                // Only the first lines of long git output.
                .child(text.lines().take(2).collect::<Vec<_>>().join("  "))
        });
        let busy = self.git_task.is_some();
        div()
            .flex()
            .flex_row()
            .gap_2()
            .flex_shrink_0()
            .h(px(self.commit_height))
            .relative()
            .p_2()
            .border_t_1()
            .border_color(chrome::divider())
            .bg(chrome::bar_background())
            .child(self.render_commit_handle(cx))
            .child(div().flex_1().h_full().child(self.commit_box.clone()))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .w(px(300.0))
                    // Make the area small (one line) or big, or back.
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap_1()
                            .child(
                                button(
                                    "commit-smaller",
                                    if self.commit_restore.is_some() { "▴ Restore" } else { "▾ Smaller" },
                                )
                                .text_xs()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    match this.commit_restore.take() {
                                        Some(height) => this.commit_height = height,
                                        None => {
                                            this.commit_restore = Some(this.commit_height);
                                            this.commit_height = COMMIT_MIN_HEIGHT;
                                        }
                                    }
                                    cx.notify();
                                })),
                            )
                            .child(button("commit-bigger", "▴ Bigger").text_xs().on_click(
                                cx.listener(|this, _, window, cx| {
                                    let window_height = f32::from(window.viewport_size().height);
                                    let room = (window_height - DIFF_MIN_HEIGHT).max(COMMIT_MIN_HEIGHT);
                                    this.commit_restore = None;
                                    this.commit_height = (this.commit_height + 120.0).min(room);
                                    cx.notify();
                                }),
                            ))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(chrome::hint_text())
                                    .child("or drag the top edge"),
                            ),
                    )
                    .child(
                        div()
                            .id("amend")
                            .flex()
                            .flex_row()
                            .gap_2()
                            .cursor_pointer()
                            .text_color(chrome::bar_text())
                            .child(if self.amend { "☑" } else { "☐" })
                            .child("Amend last commit (a)")
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_amend(cx))),
                    )
                    .child(
                        button(
                            "commit",
                            if busy {
                                "Working…".to_string()
                            } else if self.amend {
                                "Amend commit".to_string()
                            } else {
                                format!("Commit {}", plural(staged, "file"))
                            },
                        )
                        .py_1()
                        .bg(chrome::accent())
                        .text_color(chrome::text_on_accent())
                        .on_click(cx.listener(|this, _, _, cx| this.commit(cx))),
                    )
                    .children(message),
            )
            .into_any_element()
    }
}

impl ChangesView {
    /// The strip over the lists' right edge: drag it to make them
    /// narrower or wider; double-click it for the default width.
    fn render_list_handle(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("changes-list-resize")
            .absolute()
            .top_0()
            .bottom_0()
            .left(px(self.list_width - HANDLE_SIZE / 2.0))
            .w(px(HANDLE_SIZE))
            .cursor_col_resize()
            .on_drag(ListResize, |_, _, _, cx| {
                cx.stop_propagation();
                cx.new(|_| gpui::Empty)
            })
            .on_drag_move(cx.listener(|this, event: &DragMoveEvent<ListResize>, window, cx| {
                // The view spans the window, so the edge is at the mouse.
                let room = f32::from(window.viewport_size().width) - DIFF_MIN_WIDTH;
                let width = f32::from(event.event.position.x)
                    .clamp(LIST_MIN_WIDTH, room.max(LIST_MIN_WIDTH));
                if width != this.list_width {
                    this.list_width = width;
                    cx.notify();
                }
            }))
            .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                if event.click_count() == 2 {
                    this.list_width = LIST_WIDTH;
                    cx.notify();
                }
            }))
            .into_any_element()
    }

    /// The strip over the commit area's top edge: drag it to make the
    /// area shorter or taller; double-click it for the default height.
    fn render_commit_handle(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("changes-commit-resize")
            .absolute()
            .left_0()
            .right_0()
            .top(px(-HANDLE_SIZE / 2.0))
            .h(px(HANDLE_SIZE))
            .cursor_row_resize()
            .flex()
            .justify_center()
            .items_center()
            // A grip in the middle shows it can be dragged.
            .child(div().w(px(48.0)).h(px(3.0)).rounded_sm().bg(chrome::hint_text()))
            .hover(|style| style.bg(chrome::divider()))
            .on_drag(CommitResize, |_, _, _, cx| {
                cx.stop_propagation();
                cx.new(|_| gpui::Empty)
            })
            .on_drag_move(cx.listener(
                |this, event: &DragMoveEvent<CommitResize>, window, cx| {
                    // The area sits at the bottom of the window.
                    let window_height = f32::from(window.viewport_size().height);
                    let room = window_height - DIFF_MIN_HEIGHT;
                    let height = (window_height - f32::from(event.event.position.y))
                        .clamp(COMMIT_MIN_HEIGHT, room.max(COMMIT_MIN_HEIGHT));
                    if height != this.commit_height {
                        this.commit_height = height;
                        this.commit_restore = None;
                        cx.notify();
                    }
                },
            ))
            .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                if event.click_count() == 2 {
                    this.commit_height = COMMIT_HEIGHT;
                    cx.notify();
                }
            }))
            .into_any_element()
    }
}

impl Render for ChangesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view_focused = self.focus_handle.is_focused(window);
        let list_focused = view_focused && self.focus == Focus::Files;
        let diff_focused = view_focused && self.focus == Focus::Diff;

        // The lists and the diff share the keys (`ChangesList` context,
        // where Space is free for leader keys); the commit box has its own.
        let main = div()
            .key_context("ChangesList")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            // A drag selecting diff lines ends wherever the button is let go.
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.dragging = false),
            )
            .flex()
            .flex_row()
            .flex_1()
            .min_h_0()
            .relative()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w(px(self.list_width))
                    .on_drag_move(cx.listener(
                        |this, event: &DragMoveEvent<ListsResize>, _, cx| {
                            let height = f32::from(event.bounds.size.height).max(1.0);
                            let share = f32::from(event.event.position.y - event.bounds.origin.y)
                                / height;
                            this.unstaged_share = share.clamp(0.1, 0.9);
                            cx.notify();
                        },
                    ))
                    .flex_shrink_0()
                    .border_r_1()
                    .border_color(chrome::divider())
                    .child(self.render_list(false, list_focused, cx))
                    .child(self.render_lists_handle(cx))
                    .child(self.render_list(true, list_focused, cx)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(self.render_diff(diff_focused, cx)),
            )
            // Added last so it's above the diff next to the edge.
            .child(self.render_list_handle(cx));

        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(chrome::window_background())
            .text_color(syntax_theme::text())
            .font_family(self.font.family.clone())
            .text_size(self.font.size)
            .child(self.render_header(cx))
            .children(self.render_question(cx))
            .child(main)
            .child(self.render_commit_area(cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diff_rows_map_to_hunks_and_lines() {
        let diff = FileDiff::parse(
            "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1,2 +1,2 @@\n-a\n+b\n@@ -9,1 +9,2 @@\n x\n+y\n",
        );
        assert_eq!(diff_row_count(&diff), 6);
        assert_eq!(row_at(&diff, 0), Some((0, None)));
        assert_eq!(row_at(&diff, 2), Some((0, Some(1))));
        assert_eq!(row_at(&diff, 3), Some((1, None)));
        assert_eq!(row_at(&diff, 5), Some((1, Some(1))));
        assert_eq!(row_at(&diff, 6), None);
        assert_eq!(hunk_row(&diff, 1), Some(3));
        assert_eq!(hunk_row(&diff, 2), None);
    }
}

/// The tooltip with the repository's full path.
pub(super) struct PathTip(pub String);

impl Render for PathTip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .bg(chrome::bar_background())
            .text_color(chrome::bar_text())
            .border_1()
            .border_color(chrome::divider())
            .rounded_sm()
            .text_xs()
            .child(format!("{}  (click: show another repository)", self.0))
    }
}
