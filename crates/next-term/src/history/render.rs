//! Drawing the History view: header, commit graph and list, commit
//! details, its files, and the selected file's diff.

use std::time::{SystemTime, UNIX_EPOCH};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Bounds, Context, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, PathBuilder, Pixels, Render, Rgba, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, canvas, div, fill, point, px, size,
    uniform_list,
};
use nt_git::{GraphRow, RefKind};
use nt_syntax::HighlightKind;

use super::{DiffRowKind, Focus, HistoryView, SearchKind, ago};
use crate::{chrome, syntax_theme};

/// Width of one graph lane.
const LANE_WIDTH: f32 = 14.0;
/// Radius of a commit's dot.
const DOT_RADIUS: f32 = 3.5;

/// The colour of graph lane `lane`.
fn lane_color(lane: usize) -> Rgba {
    const KINDS: [HighlightKind; 7] = [
        HighlightKind::Keyword,
        HighlightKind::Function,
        HighlightKind::String,
        HighlightKind::Type,
        HighlightKind::Number,
        HighlightKind::Tag,
        HighlightKind::Constant,
    ];
    syntax_theme::color(KINDS[lane % KINDS.len()])
}

/// The colour of a branch / tag badge.
fn ref_color(kind: RefKind) -> Rgba {
    match kind {
        RefKind::Head => chrome::accent(),
        RefKind::Branch => syntax_theme::added(),
        RefKind::Remote => syntax_theme::color(HighlightKind::Type),
        RefKind::Tag => syntax_theme::color(HighlightKind::Number),
        RefKind::Stash => chrome::hint_text(),
    }
}

/// Draws one row of the graph: its lines and the commit's dot.
fn graph_cell(row: GraphRow, height: Pixels) -> impl IntoElement {
    let width = px(LANE_WIDTH * row.width.max(1) as f32);
    canvas(
        |_, _, _| {},
        move |bounds: Bounds<Pixels>, _, window, _| {
            let x = |lane: usize| bounds.origin.x + px(LANE_WIDTH * lane as f32 + LANE_WIDTH / 2.0);
            let top = bounds.origin.y;
            let middle = bounds.origin.y + bounds.size.height / 2.0;
            let bottom = bounds.origin.y + bounds.size.height;
            for line in &row.lines {
                let (start, end) = if line.top {
                    (point(x(line.from), top), point(x(line.to), middle))
                } else {
                    (point(x(line.from), middle), point(x(line.to), bottom))
                };
                let mut path = PathBuilder::stroke(px(1.5));
                path.move_to(start);
                if start.x == end.x {
                    path.line_to(end);
                } else {
                    // A soft bend for lines changing lane.
                    let control = if line.top {
                        point(start.x, end.y)
                    } else {
                        point(end.x, start.y)
                    };
                    path.curve_to(end, control);
                }
                if let Ok(path) = path.build() {
                    window.paint_path(path, lane_color(line.lane));
                }
            }
            let center = point(x(row.column), middle);
            let radius = px(DOT_RADIUS);
            window.paint_quad(
                fill(
                    Bounds::new(
                        point(center.x - radius, center.y - radius),
                        size(radius * 2.0, radius * 2.0),
                    ),
                    lane_color(row.column),
                )
                .corner_radii(radius),
            );
        },
    )
    .w(width)
    .h(height)
    .flex_shrink_0()
}

/// A small button.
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

impl HistoryView {
    /// The line at the top: what's shown, the All branches switch, the
    /// search being typed, hints.
    fn render_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let project = self
            .repo
            .as_ref()
            .and_then(|repo| repo.root().file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let middle: AnyElement = if let Some(search) = &self.search {
            let label = match search.kind {
                SearchKind::Text => "Find",
                SearchKind::Pickaxe => "Commits changing",
            };
            let cursor = if search.typing { "▏" } else { "" };
            let hint = if search.typing {
                "Enter: find · Esc: cancel"
            } else {
                "n / N: next / previous · Esc: clear"
            };
            div()
                .flex()
                .gap_2()
                .child(div().text_color(chrome::view_active()).child(format!(
                    "{label}: {}{cursor}",
                    search.text
                )))
                .child(div().text_color(chrome::hint_text()).child(hint))
                .into_any_element()
        } else if let Some((text, is_error)) = &self.message {
            div()
                .truncate()
                .text_color(if *is_error {
                    chrome::error_text()
                } else {
                    chrome::hint_text()
                })
                .child(text.clone())
                .into_any_element()
        } else {
            div()
                .truncate()
                .text_color(chrome::hint_text())
                .child("a all branches · / find · S commits changing text · Tab files/diff · y copy id · o open · q leave")
                .into_any_element()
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
            .child(div().font_weight(FontWeight::BOLD).child(if project.is_empty() {
                "History".to_string()
            } else {
                format!("History · {project}")
            }))
            .child(
                button(
                    "history-all",
                    if self.all { "● All branches" } else { "○ All branches" },
                )
                .when(self.all, |b| {
                    b.bg(chrome::accent()).text_color(chrome::text_on_accent())
                })
                .on_click(cx.listener(|this, _, _, cx| this.toggle_all(cx))),
            )
            .when_some(self.path.clone(), |header, path| {
                header.child(
                    button("history-path", format!("file: {path}  ×"))
                        .on_click(cx.listener(|this, _, _, cx| this.clear_path(cx))),
                )
            })
            .child(div().flex_1().min_w_0().child(middle))
            .child(div().text_color(chrome::hint_text()).child(if self.load_task.is_some() {
                "Loading…".to_string()
            } else {
                format!("{} commits", self.commits.len())
            }))
            .child(
                button("history-refresh", "Refresh")
                    .on_click(cx.listener(|this, _, _, cx| this.reload(cx))),
            )
            .into_any_element()
    }

    /// Commit rows `range`: graph, badges, subject, author, age.
    fn render_commit_rows(
        &mut self,
        range: std::ops::Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let height = self.font.row_height();
        let focused = self.focus_handle.is_focused(window) && self.focus == Focus::Commits;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |time| time.as_secs() as i64);
        range
            .filter_map(|row| Some((row, self.commits.get(row)?, self.graph.get(row)?)))
            .map(|(row, commit, graph)| {
                let selected = row == self.selected;
                let matched = self.matches(row);
                let (background, text) = match (selected, focused) {
                    (true, true) => (Some(chrome::accent()), chrome::text_on_accent()),
                    (true, false) => (Some(syntax_theme::current_line()), syntax_theme::text()),
                    _ => (None, syntax_theme::text()),
                };
                let mut subject = div().flex().items_center().gap_1().flex_1().min_w_0();
                for label in &commit.refs {
                    let color = ref_color(label.kind);
                    subject = subject.child(
                        div()
                            .flex_shrink_0()
                            .px_1()
                            .rounded_sm()
                            .border_1()
                            .border_color(color)
                            .text_color(if selected && focused { text } else { color })
                            .when(label.kind == RefKind::Head, |badge| {
                                badge.font_weight(FontWeight::BOLD)
                            })
                            .child(label.name.clone()),
                    );
                }
                subject = subject.child(
                    div()
                        .truncate()
                        .when(matched && !selected, |d| d.bg(syntax_theme::selection()))
                        .child(commit.subject.clone()),
                );
                div()
                    .id(("commit", row))
                    .flex()
                    .items_center()
                    .gap_2()
                    .h(height)
                    .pr_2()
                    .whitespace_nowrap()
                    .text_color(text)
                    .when_some(background, |d, color| d.bg(color))
                    .child(graph_cell(graph.clone(), height))
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_color(if selected && focused {
                                text
                            } else {
                                syntax_theme::line_number()
                            })
                            .child(commit.short_id().to_string()),
                    )
                    .child(subject)
                    .child(
                        div()
                            .flex_shrink_0()
                            .w(px(140.0))
                            .truncate()
                            .text_color(if selected && focused {
                                text
                            } else {
                                syntax_theme::line_number()
                            })
                            .child(commit.author.clone()),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .w(px(40.0))
                            .text_color(if selected && focused {
                                text
                            } else {
                                syntax_theme::line_number()
                            })
                            .child(ago(commit.time, now)),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            window.focus(&this.focus_handle, cx);
                            this.focus = Focus::Commits;
                            this.select(row, cx);
                        }),
                    )
                    .into_any_element()
            })
            .collect()
    }

    /// The commit's details above its diff.
    fn render_details(&self) -> AnyElement {
        let Some(details) = &self.details else {
            return div()
                .p_2()
                .text_color(chrome::hint_text())
                .child(if self.commits.is_empty() {
                    "No commits"
                } else {
                    "Loading…"
                })
                .into_any_element();
        };
        let field = |name: &str, value: String| {
            div()
                .flex()
                .gap_2()
                .child(
                    div()
                        .w(px(80.0))
                        .flex_shrink_0()
                        .text_color(syntax_theme::line_number())
                        .child(name.to_string()),
                )
                .child(div().truncate().child(value))
        };
        let parents = details
            .parents
            .iter()
            .map(|id| id[..id.len().min(8)].to_string())
            .collect::<Vec<_>>()
            .join(", ");
        let mut block = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .px_2()
            .py_1()
            .border_b_1()
            .border_color(chrome::divider())
            .child(field("Commit", details.id.clone()))
            .child(field(
                "Author",
                format!("{} <{}>  {}", details.author, details.email, details.author_date),
            ));
        if details.committer != details.author || details.commit_date != details.author_date {
            block = block.child(field(
                "Committer",
                format!("{}  {}", details.committer, details.commit_date),
            ));
        }
        if !parents.is_empty() {
            block = block.child(field("Parents", parents));
        }
        // The message, up to a few lines (the diff needs the room).
        let lines: Vec<&str> = details.message.lines().collect();
        let mut message = div().flex().flex_col().pt_1();
        for (index, line) in lines.iter().take(8).enumerate() {
            message = message.child(
                div()
                    .min_h(px(4.0))
                    .when(index == 0, |d| d.font_weight(FontWeight::BOLD))
                    .child(line.to_string()),
            );
        }
        if lines.len() > 8 {
            message = message.child(
                div()
                    .text_color(chrome::hint_text())
                    .child(format!("… {} more lines", lines.len() - 8)),
            );
        }
        block.child(message).into_any_element()
    }

    /// The files of the commit, on the right.
    fn render_files(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let focused = self.focus_handle.is_focused(window) && self.focus == Focus::Files;
        let mut list = div()
            .id("history-files")
            .flex()
            .flex_col()
            .size_full()
            .overflow_y_scroll();
        let Some(details) = &self.details else {
            return list.into_any_element();
        };
        for (index, file) in details.files.iter().enumerate() {
            let selected = index == self.file;
            let color = match file.status {
                'A' => syntax_theme::added(),
                'D' => syntax_theme::removed(),
                'R' | 'C' => syntax_theme::color(HighlightKind::Type),
                _ => syntax_theme::modified(),
            };
            let name = match &file.old_path {
                Some(old) => format!("{old} → {}", file.path),
                None => file.path.clone(),
            };
            list = list.child(
                div()
                    .id(("history-file", index))
                    .flex()
                    .gap_2()
                    .px_2()
                    .whitespace_nowrap()
                    .when(selected, |d| {
                        d.bg(if focused {
                            chrome::accent()
                        } else {
                            syntax_theme::current_line()
                        })
                    })
                    .text_color(if selected && focused {
                        chrome::text_on_accent()
                    } else {
                        syntax_theme::text()
                    })
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_color(if selected && focused {
                                chrome::text_on_accent()
                            } else {
                                color
                            })
                            .child(file.status.to_string()),
                    )
                    .child(div().truncate().child(name))
                    .on_click(cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                        window.focus(&this.focus_handle, cx);
                        this.focus = Focus::Files;
                        this.select_file(index, cx);
                        if event.click_count() == 2 {
                            this.open_file(cx);
                        }
                    })),
            );
        }
        list.into_any_element()
    }

    /// Diff rows `range`.
    fn render_diff_rows(
        &mut self,
        range: std::ops::Range<usize>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let height = self.font.row_height();
        let number = |n: Option<usize>| n.map_or("    ".to_string(), |n| format!("{n:>4}"));
        range
            .filter_map(|index| self.diff.get(index))
            .map(|row| {
                let (sign, background, color) = match row.kind {
                    DiffRowKind::Added => (
                        "+",
                        Some(syntax_theme::added_background()),
                        syntax_theme::text(),
                    ),
                    DiffRowKind::Removed => (
                        "-",
                        Some(syntax_theme::removed_background()),
                        syntax_theme::text(),
                    ),
                    DiffRowKind::Context => (" ", None, syntax_theme::text()),
                    DiffRowKind::Hunk => ("", Some(chrome::bar_background()), chrome::hint_text()),
                    DiffRowKind::Note => ("", None, chrome::hint_text()),
                };
                let text = crate::analyze::display_text(&row.text, &[]).0;
                let line = div()
                    .flex()
                    .h(height)
                    .whitespace_nowrap()
                    .text_color(color)
                    .when_some(background, |d, c| d.bg(c));
                match row.kind {
                    DiffRowKind::Hunk | DiffRowKind::Note => line.px_2().child(text),
                    _ => line
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_color(syntax_theme::line_number())
                                .child(format!(
                                    " {} {} {sign} ",
                                    number(row.old_line),
                                    number(row.new_line)
                                )),
                        )
                        .child(text),
                }
                .into_any_element()
            })
            .collect()
    }
}

impl Render for HistoryView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let diff_focused = self.focus_handle.is_focused(window) && self.focus == Focus::Diff;
        let commits = uniform_list(
            "history-commits",
            self.commits.len(),
            cx.processor(Self::render_commit_rows),
        )
        .track_scroll(&self.list_scroll)
        .size_full();
        let diff = uniform_list(
            "history-diff",
            self.diff.len(),
            cx.processor(Self::render_diff_rows),
        )
        .track_scroll(&self.diff_scroll)
        .size_full();

        let bottom = div()
            .flex()
            .flex_row()
            .flex_grow(2.0)
            .flex_basis(px(0.0))
            .min_h_0()
            .border_t_1()
            .border_color(chrome::divider())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .when(diff_focused, |d| {
                        d.border_l_2().border_color(chrome::accent())
                    })
                    .child(self.render_details())
                    .child(div().flex_1().min_h_0().child(diff)),
            )
            .child(
                div()
                    .w(px(320.0))
                    .flex_shrink_0()
                    .h_full()
                    .border_l_1()
                    .border_color(chrome::divider())
                    .child(self.render_files(window, cx)),
            );

        div()
            .key_context("HistoryList")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .flex()
            .flex_col()
            .size_full()
            .bg(chrome::window_background())
            .text_color(syntax_theme::text())
            .font_family(self.font.family.clone())
            .text_size(self.font.size)
            .child(self.render_header(cx))
            .child(
                div()
                    .flex_grow(3.0)
                    .flex_basis(px(0.0))
                    .min_h_0()
                    .child(commits),
            )
            .child(bottom)
    }
}
