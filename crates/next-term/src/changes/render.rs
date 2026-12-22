//! Drawing the Changes view: header, file lists, diff, commit box.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, ClickEvent, Context, DragMoveEvent, ElementId, FontWeight, InteractiveElement as _, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Window, anchored, canvas, deferred, div, px,
    uniform_list,
};
use nt_git::{ChangeKind, FileDiff, FileEntry, LineKind};

use super::{ChangesView, DiffAction, Focus, Remote, Selection};
use crate::font::CellMetrics;
use crate::resize::Resize;
use crate::scrollbar;
use crate::icons::Icon;
use crate::{chrome, syntax_theme};

/// The columns before a diff line's text: both line numbers, and the sign.
const GUTTER_COLUMNS: usize = 14;

/// A diff line as it's drawn: tabs as spaces, so columns line up.
fn shown_text(text: &str) -> String {
    text.replace('\t', "    ")
}

/// The longest line of `diff`, in columns.
pub(super) fn widest_line(diff: &FileDiff) -> usize {
    let lines = diff.hunks.iter().flat_map(|hunk| &hunk.lines);
    lines.map(|line| shown_text(&line.text).chars().count()).max().unwrap_or(0)
}

/// Default width of the file lists column.
pub(super) const LIST_WIDTH: f32 = 340.0;
/// Default height of the commit area (message, Amend, Commit), under the
/// staged files.
pub(super) const COMMIT_HEIGHT: f32 = 190.0;
/// The smallest the lists and the commit area can be dragged to.
const LIST_MIN_WIDTH: f32 = 200.0;
const COMMIT_MIN_HEIGHT: f32 = 130.0;
/// How much room dragging them bigger leaves for the diff.
const DIFF_MIN_WIDTH: f32 = 200.0;
/// What the lists keep when the commit area is dragged taller.
const LISTS_MIN_HEIGHT: f32 = 220.0;
/// The space between the view's surfaces.
const GAP: f32 = 8.0;
/// Thickness of the invisible strip over an edge that can be dragged.
const HANDLE_SIZE: f32 = 8.0;

/// What's dragged when the lists' right edge is dragged.
struct ListResize;
/// What's dragged when the commit area's top edge is dragged.
struct CommitResize;
/// What's dragged when the line between the two lists is dragged.
struct ListsResize;
/// Height of one diff row.
const DIFF_ROW_HEIGHT: f32 = 22.0;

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

/// A path: its folders quietly, then the file's name.
fn split_path(path: &str) -> (&str, &str) {
    path.split_at(path.rfind('/').map_or(0, |slash| slash + 1))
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
            Some(root) => repo_name(root),
            None if self.refresh_task.is_some() => "Loading…".to_string(),
            None => format!("{} (no git)", repo_name(&self.folder)),
        };
        // Commits to pull and to push (as of the last fetch) are on the
        // buttons that do it.
        let (ahead, behind) = self.ahead_behind.unwrap_or_default();
        let counted = |label: &str, count: usize| if count == 0 { label.to_string() } else { format!("{label} {count}") };
        let no_upstream = self.repo.is_some() && self.ahead_behind.is_none();
        let repo_menu = self.repo_menu.then(|| self.render_repo_menu(cx));
        let more_menu = self.more_menu.then(|| self.render_more_menu(cx));
        let remote_button = |id: &'static str, label: String, remote: Remote| {
            chrome::button(id, label).h(px(26.0)).on_click(cx.listener(move |this, _, _, cx| this.remote(remote, cx)))
        };
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap_1p5()
            .flex_shrink_0()
            .h(px(34.0))
            .pb_1()
            .text_color(chrome::hint_text())
            .child(
                div()
                    .id("changes-repo")
                    .relative()
                    .flex()
                    .min_w_0()
                    .items_center()
                    .gap_2()
                    .h(px(28.0))
                    .px_2()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(|style| style.bg(chrome::divider()))
                    .child(div().font_weight(FontWeight::BOLD).text_color(chrome::text()).child(repo_label))
                    .child(div().truncate().child(self.branch.clone()))
                    .child(Icon::ChevronDown.draw_sized(chrome::hint_text(), 14.0))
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
            .children(repo_menu)
            .when(no_upstream, |header| header.child("no upstream yet"))
            .child(div().flex_1())
            .when(self.repo.is_some(), |header| {
                header
                    .child(remote_button("changes-fetch", "Fetch".into(), Remote::Fetch))
                    .child(remote_button("changes-pull", counted("Pull", behind), Remote::Pull))
                    .child(remote_button("changes-push", counted("Push", ahead), Remote::Push))
            })
            .child(
                div()
                    .relative()
                    .child(
                        chrome::quiet_button("changes-more", "")
                            .h(px(26.0))
                            .child(Icon::More.draw(chrome::bar_text()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.more_menu = !this.more_menu;
                                cx.notify();
                            })),
                    )
                    .children(more_menu),
            )
            .into_any_element()
    }

    /// The `⋯` menu: what's needed rarely, or could hurt.
    fn render_more_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let item = |id: &'static str, label: &'static str, key: &'static str| {
            div()
                .id(id)
                .flex()
                .items_center()
                .justify_between()
                .gap_4()
                .h(px(26.0))
                .px_3()
                .cursor_pointer()
                .hover(|style| style.bg(chrome::divider()))
                .child(label)
                .when(!key.is_empty(), |item| item.child(chrome::key(key)))
        };
        let list = div()
            .id("changes-more-menu")
            .flex()
            .flex_col()
            .py_1()
            .min_w(px(200.0))
            .bg(chrome::bar_background())
            .text_color(chrome::bar_text())
            .border_1()
            .border_color(chrome::divider())
            .rounded_md()
            .shadow_lg()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.more_menu = false;
                cx.notify();
            }))
            .child(item("more-refresh", "Refresh", "r").on_click(cx.listener(|this, _, _, cx| {
                this.more_menu = false;
                this.refresh(cx);
                cx.notify();
            })))
            .child(item("more-keys", "All keys", "?").on_click(cx.listener(|this, _, _, cx| {
                this.more_menu = false;
                this.show_keys = true;
                cx.notify();
            })))
            .when(self.repo.is_some(), |list| {
                list.child(div().my_1().h(px(1.0)).bg(chrome::divider())).child(
                    item("more-force-push", "Force push…", "").text_color(syntax_theme::removed()).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.more_menu = false;
                            this.remote(Remote::ForcePush, cx);
                            cx.notify();
                        },
                    )),
                )
            });
        // Under the button, its right edge at the button's.
        div()
            .absolute()
            .right_0()
            .bottom_0()
            .child(deferred(anchored().anchor(gpui::Anchor::TopRight).snap_to_window_with_margin(px(8.0)).child(list)).with_priority(2))
            .into_any_element()
    }

    /// `?`: every key, by what it's for.
    fn render_keys(&self, cx: &mut Context<Self>) -> AnyElement {
        const KEYS: [(&str, &[(&str, &str)]); 4] = [
            (
                "Files",
                &[("j / k", "select a file"), ("s", "stage, or unstage"), ("S / U", "stage / unstage all"), ("d", "discard changes"), ("o", "open in Code")],
            ),
            (
                "Lines of the diff",
                &[("Tab", "into the diff, and back"), ("] / [", "next / previous hunk"), ("v", "select lines"), ("h / l", "scroll sideways"), ("s", "stage hunk or lines"), ("d", "discard hunk or lines")],
            ),
            ("Commit", &[("c", "write the message"), ("Ctrl+Enter", "commit"), ("a", "amend the last commit")]),
            (
                "Remote and view",
                &[("f", "fetch"), ("F", "pull"), ("P", "push"), ("R", "other repository"), ("r", "refresh"), ("q", "leave")],
            ),
        ];
        let group = |(title, keys): &(&'static str, &[(&'static str, &'static str)])| {
            let mut list = div()
                .flex()
                .flex_col()
                .gap_1p5()
                .w(px(250.0))
                .child(div().font_weight(FontWeight::BOLD).text_color(chrome::text()).child(*title));
            for (key, what) in *keys {
                list = list.child(
                    div().flex().items_center().child(div().flex().w(px(92.0)).child(chrome::key(*key))).child(*what),
                );
            }
            list
        };
        let panel = div()
            .flex()
            .flex_wrap()
            .gap_6()
            .w(px(572.0))
            .p_5()
            .bg(chrome::bar_background())
            .text_color(chrome::bar_text())
            .border_1()
            .border_color(chrome::divider())
            .rounded(chrome::PANE_RADIUS)
            .shadow_lg()
            .children(KEYS.iter().map(group));
        div()
            .id("changes-keys")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(chrome::ground().opacity(0.6))
            .occlude()
            .on_click(cx.listener(|this, _, _, cx| {
                this.show_keys = false;
                cx.notify();
            }))
            .child(panel)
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
        div()
            .absolute()
            .left_0()
            .top(px(30.0))
            .child(deferred(anchored().snap_to_window_with_margin(px(8.0)).child(list)).with_priority(2))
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
                .mb(px(GAP))
                .px_3()
                .py_2()
                .rounded(chrome::PANE_RADIUS)
                .bg(syntax_theme::removed_background())
                .child(
                    div()
                        .flex_1()
                        .text_color(syntax_theme::text())
                        .child(question.text.clone()),
                )
                .child(
                    chrome::button("question-yes", "Yes (y)")
                        .text_color(syntax_theme::removed())
                        .on_click(cx.listener(|this, _, _, cx| this.answer(true, cx))),
                )
                .child(
                    chrome::quiet_button("question-no", "No (Esc)")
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
            ("Next commit", "Unstage all")
        } else {
            ("Not staged", "Stage all")
        };
        let header = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .flex_shrink_0()
            .h(px(34.0))
            .pl_3()
            .pr_1()
            .child(
                div()
                    .flex_1()
                    .font_weight(FontWeight::BOLD)
                    .text_color(chrome::text())
                    .child(format!("{title}, {}", plural(entries.len(), "file"))),
            )
            .when(!entries.is_empty(), |header| {
                header.child(
                    chrome::quiet_button(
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
            let (folder, name) = split_path(&entry.path);
            let folder = match &entry.old_path {
                Some(old) => format!("{folder}  from {old}"),
                None => folder.trim_end_matches('/').to_string(),
            };
            list = list.child(
                div()
                    .id(ElementId::Name(format!("{title}-{index}").into()))
                    .flex()
                    .flex_row()
                    .flex_shrink_0()
                    .items_center()
                    .gap_2()
                    .h(px(26.0))
                    .mx(px(4.0))
                    .px_2()
                    .rounded_md()
                    .whitespace_nowrap()
                    .when(is_selected, |row| row.bg(chrome::divider()))
                    .child(
                        div()
                            .w(px(12.0))
                            .flex_shrink_0()
                            .text_color(kind_color(entry.kind))
                            .child(entry.kind.letter().to_string()),
                    )
                    .child(div().flex_shrink_0().max_w_full().truncate().text_color(chrome::text()).child(name.to_string()))
                    .child(div().min_w_0().truncate().text_xs().text_color(chrome::hint_text()).child(folder))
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
        // The ring is on the list the keys go to.
        let has_keys = list_focused && self.selection.as_ref().map_or(!staged, |selection| selection.staged == staged);
        chrome::surface()
            .flex()
            .flex_col()
            .flex_grow(share)
            .flex_basis(px(0.0))
            .min_h(px(if staged { self.commit_height + 36.0 } else { 64.0 }))
            .bg(chrome::pane_background(has_keys))
            .border_1()
            .border_color(if has_keys { chrome::accent() } else { chrome::pane_background(false) })
            .child(header)
            .child(list)
            // What's committed, its message and the button: one block.
            .when(staged, |block| block.child(self.render_commit_area(cx)))
            .into_any_element()
    }

    /// The gap between the Unstaged and Staged lists, to drag; double-click:
    /// half each.
    fn render_lists_handle(&self, cx: &mut Context<Self>) -> AnyElement {
        let handle = div()
            .id("changes-lists-resize")
            .absolute()
            .left_0()
            .right_0()
            .top_0()
            .h(px(GAP))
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
            .h(px(GAP))
            .w_full()
            .child(gpui::deferred(handle))
            .into_any_element()
    }

    /// The buttons above the diff, for the shown file and its lines.
    fn render_diff_toolbar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let shown = self.shown.as_ref()?;
        let staged = shown.selection.staged;
        // Hunks have their own buttons; these are for selected lines, and
        // for new files, which go whole.
        let lines = self.selected_lines().map(|lines| lines.iter().map(|(_, lines)| lines.len()).sum::<usize>());
        let toggle_label = match (shown.untracked, lines) {
            (true, _) => Some("Stage file".to_string()),
            (false, Some(count)) if count > 0 => {
                Some(format!("{} {}", if staged { "Unstage" } else { "Stage" }, plural(count, "line")))
            }
            _ => None,
        };
        let discard_label =
            lines.filter(|&count| count > 0 && !staged && !shown.untracked).map(|count| format!("Discard {}", plural(count, "line")));
        let file_label = match (shown.untracked, staged) {
            (true, _) => "Delete file",
            (false, false) => "Discard file",
            (false, true) => "Reset file to HEAD",
        };
        let (folder, name) = split_path(&shown.selection.path);
        Some(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_1()
                .flex_shrink_0()
                .h(px(34.0))
                .pl_3()
                .pr_1()
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .min_w_0()
                        .whitespace_nowrap()
                        .child(div().min_w_0().truncate().text_color(chrome::hint_text()).child(folder.to_string()))
                        .child(div().flex_shrink_0().font_weight(FontWeight::MEDIUM).text_color(chrome::text()).child(name.to_string())),
                )
                .children(discard_label.map(|label| {
                    chrome::quiet_button("diff-discard", label)
                        .h(px(26.0))
                        .on_click(cx.listener(|this, _, _, cx| this.act_on_diff(DiffAction::Discard, cx)))
                }))
                .children(toggle_label.map(|label| {
                    chrome::button("diff-toggle", label)
                        .h(px(26.0))
                        .on_click(cx.listener(|this, _, _, cx| this.act_on_diff(DiffAction::Toggle, cx)))
                }))
                .child(
                    chrome::quiet_button("diff-file", file_label)
                        .h(px(26.0))
                        .text_color(syntax_theme::removed())
                        .on_click(cx.listener(|this, _, _, cx| this.discard_selected_file(cx))),
                )
                .child(
                    chrome::button("diff-open", "Open in Code")
                        .h(px(26.0))
                        .on_click(cx.listener(|this, _, _, cx| this.open_selected(cx))),
                )
                .into_any_element(),
        )
    }

    /// The diff of the selected file, or a note when there's none.
    fn render_diff(&self, diff_focused: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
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
            let mut list = uniform_list(
                "changes-diff",
                rows,
                cx.processor(
                    move |this: &mut Self, range: std::ops::Range<usize>, _, cx| {
                        this.render_diff_rows(range, diff_focused, cx)
                    },
                ),
            )
            .track_scroll(&self.diff_scroll)
            .size_full();
            // A sideways swipe scrolls sideways (below), not down.
            list.style().restrict_scroll_to_axis = Some(true);
            self.scrolling_sideways(list.into_any_element(), shown.widest, window, cx)
        };
        div()
            .flex()
            .flex_col()
            .size_full()
            .children(self.render_diff_toolbar(cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .font_family(self.font.family.clone())
                    .text_size(self.font.size)
                    .child(body),
            )
            .into_any_element()
    }

    /// The diff, with a bar under it if its longest line (`widest` columns)
    /// doesn't fit beside the line numbers.
    fn scrolling_sideways(&self, list: AnyElement, widest: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let cell = f32::from(CellMetrics::measure(&self.font, window).width);
        let drawn_width = self.diff_width.get();
        let columns = GUTTER_COLUMNS + widest + 2;
        self.hscroll.set_sizes(drawn_width, columns as f32 * cell);
        let bar = scrollbar::horizontal_scrollbar("changes-hscrollbar", &self.hscroll, px(0.0), px(0.0));
        let width = self.diff_width.clone();
        div()
            .relative()
            .flex_1()
            .min_h_0()
            // The last row ends above the bar.
            .when(bar.is_some(), |panel| panel.pb(px(scrollbar::HEIGHT)))
            // How much shows: the bar is drawn again when that changed.
            .child(
                canvas(
                    move |bounds, window, _| {
                        width.set(f32::from(bounds.size.width));
                        if width.get() != drawn_width {
                            window.on_next_frame(|window, _| window.refresh());
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(list)
            .children(bar)
            // A touchpad swipe, or Shift + the wheel.
            .on_scroll(cx.listener(|this, event: &gpui::ScrollEvent, window, cx| {
                let before = this.hscroll.offset();
                this.hscroll.scroll_by(-f32::from(event.delta.pixel_delta(window.line_height()).x));
                if this.hscroll.offset() != before {
                    cx.notify();
                }
            }))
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
        let shift = px(self.hscroll.offset());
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
                    // The top of a card: ground above it, then its header
                    // with what can be done to it.
                    return mouse(div())
                        .w_full()
                        .h(row_height)
                        .when(row > 0, |top| top.pt(px(4.0)))
                        .text_xs()
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_1()
                                .size_full()
                                .pl_3()
                                .pr_1()
                                .rounded_t(px(6.0))
                                .bg(chrome::bar_background())
                                .text_color(if picked { chrome::accent() } else { chrome::hint_text() })
                                .child(div().flex_1().min_w_0().truncate().child(hunk.header.clone()))
                                .when(!staged && !untracked, |header| {
                                    header.child(
                                        chrome::quiet_button(("hunk-discard", row), "Discard")
                                            .h(px(16.0))
                                            .on_click(cx.listener(
                                            move |this, _, window, cx| this.act_on_hunk(row, DiffAction::Discard, window, cx),
                                        )),
                                    )
                                })
                                .child(chrome::button(("hunk", row), label).h(px(16.0)).on_click(cx.listener(
                                            move |this, _, window, cx| this.act_on_hunk(row, DiffAction::Toggle, window, cx),
                                        ))),
                        )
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
                    .w_full()
                    .flex()
                    .flex_row()
                    .h(row_height)
                    .line_height(row_height)
                    .whitespace_nowrap()
                    .bg(background.unwrap_or_else(|| chrome::pane_background(false)))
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
                    // Moved left by the sideways scroll; the numbers stay.
                    .child(
                        div().flex_1().min_w_0().overflow_hidden().child(
                            div().flex().ml(-shift).child(
                                div()
                                    .flex_shrink_0()
                                    .text_color(if line.kind == LineKind::NoNewline {
                                        chrome::hint_text()
                                    } else {
                                        syntax_theme::text()
                                    })
                                    .child(shown_text(&line.text)),
                            ),
                        ),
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
                .flex_shrink_0()
                .text_xs()
                // Only the start of long git output.
                .line_clamp(3)
                .child(text.lines().take(3).collect::<Vec<_>>().join("  "))
        });
        let busy = self.git_task.is_some();
        let label = if busy {
            "Working…".to_string()
        } else if self.amend {
            "Amend the last commit".to_string()
        } else if staged == 0 {
            "Stage a file to commit".to_string()
        } else {
            format!("Commit {}", plural(staged, "file"))
        };
        // Amending may only change the message: nothing needs staging.
        let ready = !busy && (staged > 0 || self.amend);
        let commit = if ready {
            chrome::primary_button("commit", label)
                .font_weight(FontWeight::MEDIUM)
                .on_click(cx.listener(|this, _, _, cx| this.commit(cx)))
        } else {
            chrome::disabled_button("commit", label)
        };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .flex_shrink_0()
            .h(px(self.commit_height))
            .relative()
            .px_3()
            .pb_3()
            .pt_2()
            .child(self.render_commit_handle(cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .font_family(self.font.family.clone())
                    .text_size(self.font.size)
                    .child(self.commit_box.clone()),
            )
            .children(message)
            .child(
                div()
                    .id("amend")
                    .flex()
                    .flex_row()
                    .flex_shrink_0()
                    .gap_2()
                    .cursor_pointer()
                    .text_color(chrome::bar_text())
                    .child(if self.amend { "☑" } else { "☐" })
                    .child("Amend the last commit")
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_amend(cx))),
            )
            .child(commit.h(px(30.0)))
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
            .left(px(self.list_width))
            .w(px(HANDLE_SIZE))
            .cursor_col_resize()
            .on_drag(Resize::<ListResize>::new(self.list_width), Resize::begin)
            .on_drag_move(cx.listener(|this, event: &DragMoveEvent<Resize<ListResize>>, window, cx| {
                let room = f32::from(window.viewport_size().width) - DIFF_MIN_WIDTH;
                let width = event.drag(cx).width(event.event.position)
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
            .top_0()
            .h(px(HANDLE_SIZE))
            .cursor_row_resize()
            .flex()
            .justify_center()
            .items_center()
            // A grip in the middle shows it can be dragged.
            .child(div().w(px(32.0)).h(px(3.0)).rounded_full().bg(chrome::divider()))
            .on_drag(Resize::<CommitResize>::new(self.commit_height), Resize::begin)
            .on_drag_move(cx.listener(
                |this, event: &DragMoveEvent<Resize<CommitResize>>, window, cx| {
                    let room = f32::from(window.viewport_size().height) - LISTS_MIN_HEIGHT;
                    let height = event.drag(cx).height_from_bottom(event.event.position)
                        .clamp(COMMIT_MIN_HEIGHT, room.max(COMMIT_MIN_HEIGHT));
                    if height != this.commit_height {
                        this.commit_height = height;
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
                    .h_full()
                    .child(self.render_list(false, list_focused, cx))
                    .child(self.render_lists_handle(cx))
                    .child(self.render_list(true, list_focused, cx)),
            )
            .child(
                chrome::surface()
                    .flex_1()
                    .ml(px(GAP))
                    .min_w_0()
                    .h_full()
                    .bg(chrome::ground())
                    .border_1()
                    .border_color(if diff_focused { chrome::accent() } else { chrome::ground() })
                    .child(self.render_diff(diff_focused, window, cx)),
            )
            // Added last so it's above the diff next to the edge.
            .child(self.render_list_handle(cx));

        div()
            .flex()
            .flex_col()
            .size_full()
            .relative()
            .text_color(syntax_theme::text())
            .text_sm()
            .child(self.render_header(cx))
            .children(self.render_question(cx))
            .child(main)
            .children(self.show_keys.then(|| self.render_keys(cx)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_longest_line_counts_tabs_as_shown() {
        let diff = FileDiff::parse(
            "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1,1 +1,2 @@\n-abc\n+\tab\n@@ -9,1 +9,1 @@\n é\n",
        );
        assert_eq!(widest_line(&diff), 6);
        assert_eq!(widest_line(&FileDiff::parse("")), 0);
    }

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
