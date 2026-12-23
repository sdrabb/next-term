//! Drawing the History view: header, commit graph and list, commit
//! details, its files, and the selected file's diff.

use std::time::{SystemTime, UNIX_EPOCH};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Bounds, Context, Div, DragMoveEvent, FontWeight,
    HighlightStyle, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, ParentElement as _, PathBuilder, Pixels, Render, Rgba,
    Stateful, StatefulInteractiveElement as _, Styled as _, StyledText, Window, anchored, canvas, deferred,
    div, fill, point, px, size, uniform_list,
};
use nt_git::{GraphRow, RefKind};
use nt_syntax::HighlightKind;

use super::comments::DraftBox;
use super::text::{self, TextStyle};
use super::{Focus, HistoryView, SearchKind, ago, menu};
use crate::font::CellMetrics;
use crate::{chrome, scrollbar, syntax_theme};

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

/// The colour of a file's status letter.
pub(super) fn status_color(status: char) -> Rgba {
    match status {
        'A' => syntax_theme::added(),
        'D' => syntax_theme::removed(),
        'R' | 'C' => syntax_theme::color(HighlightKind::Type),
        _ => syntax_theme::modified(),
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


impl HistoryView {
    /// What's being typed or asked, or the last message, if there's any.
    pub(super) fn render_says(&self) -> Option<AnyElement> {
        Some(if let Some(input) = &self.filter_input {
            div()
                .flex()
                .gap_2()
                .child(div().flex_shrink_0().text_color(chrome::view_active()).child("Filter:"))
                .child(input.render(chrome::view_active()))
                .child(div().text_color(chrome::hint_text()).truncate().child(
                    "author:  message words  pr  pr:123  since:2w  until:  changes:  path:  merges:no · Enter / Esc",
                ))
                .into_any_element()
        } else if let Some(question) = &self.question {
            div()
                .flex()
                .gap_2()
                .child(div().text_color(chrome::error_text()).child(question.text.clone()))
                .child(div().text_color(chrome::hint_text()).child("y / Enter: yes · any other key: no"))
                .into_any_element()
        } else if let Some(prompt) = &self.prompt {
            div()
                .flex()
                .gap_2()
                .child(div().flex_shrink_0().text_color(chrome::view_active()).child(format!("{}:", prompt.label)))
                .child(prompt.text.render(chrome::view_active()))
                .child(div().text_color(chrome::hint_text()).truncate().child(match prompt.op {
                    menu::Op::Review(_) => "its number or web page, then the branch it goes to if git can't tell · Enter / Esc",
                    _ => "Enter: create · Esc: cancel",
                }))
                .into_any_element()
        } else if let Some(search) = &self.search {
            let label = match search.kind {
                SearchKind::Text => "Find",
                SearchKind::Pickaxe => "Commits changing",
            };
            let hint = if search.typing {
                "Enter: find · Esc: cancel"
            } else {
                "n / N: next / previous · Esc: clear"
            };
            div()
                .flex()
                .gap_2()
                .child(div().flex_shrink_0().text_color(chrome::view_active()).child(format!("{label}:")))
                .child(if search.typing {
                    search.text.render(chrome::view_active()).into_any_element()
                } else {
                    div().text_color(chrome::view_active()).child(search.text.text().to_string()).into_any_element()
                })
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
            return None;
        })
    }

    pub(super) fn filter_button(&self, cx: &mut Context<Self>) -> AnyElement {
        chrome::button("history-filter", if self.filter.is_active() {
            format!("filter: {}  ×", self.filter_text)
        } else {
            "Filter…".to_string()
        })
        .when(self.filter.is_active(), |b| {
            b.text_color(chrome::accent())
        })
        .on_click(cx.listener(|this, _, _, cx| {
            if this.filter.is_active() {
                this.clear_filter(cx);
            } else {
                this.filter_input = Some(crate::line_input::LineInput::default());
                cx.notify();
            }
        }))
        .into_any_element()
    }

    /// The line at the top: what's shown, the All branches switch, the
    /// search being typed, hints. (A pull request has its own, in
    /// `review.rs`.)
    fn render_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let project = self
            .repo
            .as_ref()
            .and_then(|repo| repo.root().file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let says = self.render_says();
        // Something to read, not only the hints.
        let width = px(if says.is_some() { 280.0 } else { 0.0 });
        let middle = says.unwrap_or_else(|| {
            // Left out where only a word of it would fit: too wide for its
            // line, it's on the next one, out of sight.
            div()
                .flex()
                .flex_wrap()
                .h(px(20.0))
                .line_height(px(20.0))
                .overflow_hidden()
                .text_color(chrome::hint_text())
                .child(div().w_full().max_w(px(1.0)).h_full())
                .child(div().flex_1().min_w(px(180.0)).truncate().child("right-click: git · p review a PR · f filter · a all branches · U fetch all · / find · Tab files/diff · y copy · q leave"))
                .into_any_element()
        });

        div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .flex_shrink_0()
            // The surface's own background: a header is part of it. Beside
            // an agent, what doesn't fit goes on a second line.
            .flex_wrap()
            .min_h(px(36.0))
            .py(px(5.0))
            .px_2()
            .text_color(chrome::bar_text())
            .child(div().font_weight(FontWeight::BOLD).child(if project.is_empty() {
                "History".to_string()
            } else {
                format!("History · {project}")
            }))
            .child(
                chrome::button("history-all", if self.all { "● All branches" } else { "○ All branches" })
                    .when(self.all, |b| b.text_color(chrome::accent()))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_all(cx))),
            )
            .child(self.filter_button(cx))
            .when_some(self.path.clone(), |header, path| {
                header.child(
                    chrome::button("history-path", format!("file: {path}  ×"))
                        .on_click(cx.listener(|this, _, _, cx| this.clear_path(cx))),
                )
            })
            .child(div().flex_1().min_w(width).child(middle))
            .child(div().text_color(chrome::hint_text()).child(if self.load_task.is_some() {
                "Loading…".to_string()
            } else {
                match self.commits.len() {
                1 => "1 commit".to_string(),
                count => format!("{count} commits"),
            }
            }))
            .when(self.repo.is_some(), |header| {
                header.child(
                    chrome::button("history-pr", "Review PR…")
                        .on_click(cx.listener(|this, _, window, cx| {
                            window.focus(&this.focus_handle, cx);
                            this.choose_pull_request(cx);
                        })),
                )
                .child(
                    chrome::button("history-recent-reviews", "Recent reviews")
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_recent_reviews(cx))),
                )
                .child(
                    chrome::button("history-fetch", if self.fetching { "Fetching…" } else { "Fetch all" })
                        .on_click(cx.listener(|this, _, _, cx| this.fetch_all(cx))),
                )
            })
            .child(
                chrome::button("history-refresh", "Refresh")
                    .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
            )
            .child(
                chrome::button("history-agent", "Agent")
                    .on_click(|_, window, cx| window.dispatch_action(Box::new(crate::actions::ToggleAgentPanel), cx)),
            )
            .into_any_element()
    }

    /// Commit rows `range`: graph, badges, subject, author, age.
    pub(super) fn render_commit_rows(
        &mut self,
        range: std::ops::Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let height = self.font.row_height();
        let focused = self.focus_handle.is_focused(window) && self.focus == Focus::Commits;
        // Beside the diff there's room for the message only.
        let narrow = self.review.is_some();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |time| time.as_secs() as i64);
        range
            .filter_map(|row| Some((row, self.commits.get(row)?, self.graph.get(row)?)))
            .map(|(row, commit, graph)| {
                let selected = row == self.selected && self.whole().is_none();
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
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_2()
                    .h(height)
                    .line_height(height)
                    .pr_2()
                    .whitespace_nowrap()
                    .text_color(text)
                    .when_some(background, |d, color| d.bg(color))
                    .map(|row| if narrow { row.pl_2() } else { row.child(graph_cell(graph.clone(), height)) })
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
                    .when(!narrow, |row| row.child(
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
                    ))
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
                            // In a review, choosing one closes the list.
                            this.focus = if this.review.is_some() { Focus::Files } else { Focus::Commits };
                            this.select(row, cx);
                        }),
                    )
                    // Right-click: git commands on the commit.
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            window.focus(&this.focus_handle, cx);
                            this.focus = Focus::Commits;
                            this.select(row, cx);
                            if let Some(commit) = this.commits.get(row) {
                                let pull_request =
                                    this.repo.as_ref().and_then(|repo| repo.pull_request(&commit.subject));
                                let items = menu::commit_menu(commit, &this.current_branch, pull_request);
                                this.open_menu(items, event.position, cx);
                            }
                        }),
                    )
                    .into_any_element()
            })
            .collect()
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
            let lit = index == self.file && focused;
            let name = match &file.old_path {
                Some(old) => format!("{old} → {}", file.path),
                None => file.path.clone(),
            };
            let color = if lit { chrome::text_on_accent() } else { status_color(file.status) };
            list = list.child(
                self.file_row(index, focused, cx)
                    .child(div().flex_shrink_0().text_color(color).child(file.status.to_string()))
                    .child(div().truncate().child(name)),
            );
        }
        list.into_any_element()
    }

    /// The row of file `index`, to fill in: how it looks when selected, and
    /// what clicks do.
    pub(super) fn file_row(&self, index: usize, focused: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let selected = index == self.file;
        div()
            .id(("history-file", index))
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .whitespace_nowrap()
            .text_color(if selected && focused { chrome::text_on_accent() } else { syntax_theme::text() })
            .when(selected, |row| row.bg(if focused { chrome::accent() } else { syntax_theme::current_line() }))
                    .on_click(cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                        window.focus(&this.focus_handle, cx);
                        this.focus = Focus::Files;
                        this.select_file(index, cx);
                        if event.click_count() == 2 {
                            this.open_file(cx);
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            window.focus(&this.focus_handle, cx);
                            this.focus = Focus::Files;
                            this.select_file(index, cx);
                            let items = match (&this.repo, &this.details) {
                                (Some(repo), Some(details)) => details
                                    .files
                                    .get(index)
                                    .map(|file| menu::file_menu(file, repo.root()))
                                    .unwrap_or_default(),
                                _ => Vec::new(),
                            };
                            this.open_menu(items, event.position, cx);
                        }),
                    )
    }

    /// Text panel rows `range`: details, message, diff; selectable.
    fn render_text_rows(
        &mut self,
        range: std::ops::Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let height = self.font.row_height();
        let cell = CellMetrics::measure(&self.font, window).width;
        let reviewing = self.review.is_some();
        let cursor = self.cursor_row().filter(|_| self.focus == Focus::Diff);
        let shift = px(self.hscroll.offset());
        let selection = self
            .selection
            .filter(|(anchor, head)| anchor != head)
            .map(|(anchor, head)| text::ordered(anchor, head));
        range
            .filter_map(|index| Some((index, self.text.get(index)?)))
            .map(|(index, row)| {
                if let Some(card) = row.card {
                    return self
                        .render_card_row(index, row, card, cell, cx)
                        // Selecting goes on past it.
                        .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, window, cx| {
                            this.drag_text(index, event, window, cx);
                        }))
                        .into_any_element();
                }
                let (background, color) = match row.style {
                    TextStyle::Added => (Some(syntax_theme::added_background()), syntax_theme::text()),
                    TextStyle::Removed => {
                        (Some(syntax_theme::removed_background()), syntax_theme::text())
                    }
                    TextStyle::Header => (Some(chrome::bar_background()), chrome::view_active()),
                    TextStyle::Hint => (None, chrome::hint_text()),
                    TextStyle::Title | TextStyle::Plain => (None, syntax_theme::text()),
                };
                let selected = selection.and_then(|(start, end)| {
                    text::selected_in_row(start, end, index, row.len())
                });
                // An empty row in a selection shows one selected space.
                let shown = if row.text.is_empty() && selected.is_some() {
                    " ".to_string()
                } else {
                    row.text.clone()
                };
                let highlights = selected
                    .map(|chars| {
                        let range = if row.text.is_empty() {
                            0..1
                        } else {
                            text::byte_range(&row.text, chars)
                        };
                        vec![(
                            range,
                            HighlightStyle {
                                background_color: Some(syntax_theme::selection().into()),
                                ..HighlightStyle::default()
                            },
                        )]
                    })
                    .unwrap_or_default();
                // The words that differ, under the selection.
                let words = if row.style == TextStyle::Added { syntax_theme::added() } else { syntax_theme::removed() };
                let words = row.words.iter().map(|chars| {
                    let mark = HighlightStyle {
                        background_color: Some(Rgba { a: 0.32, ..words }.into()),
                        ..HighlightStyle::default()
                    };
                    (text::byte_range(&row.text, chars.clone()), mark)
                });
                let highlights: Vec<_> = gpui::combine_highlights(words, highlights).collect();
                div()
                    .group("diff-row")
                    .relative()
                    .w_full()
                    .flex()
                    .h(height)
                    .line_height(height)
                    .whitespace_nowrap()
                    .text_color(color)
                    .when_some(background, |d, c| d.bg(c))
                    .when(cursor == Some(index), |line| {
                        line.when(background.is_none(), |line| line.bg(syntax_theme::current_line()))
                            .child(div().absolute().left_0().top_0().w(px(3.0)).h_full().bg(chrome::accent()))
                    })
                    .when(row.style == TextStyle::Title, |d| d.font_weight(FontWeight::BOLD))
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_color(syntax_theme::line_number())
                            .child(row.prefix.clone()),
                    )
                    // Moved left by the sideways scroll; the prefix stays.
                    .child(
                        div().flex_1().min_w_0().overflow_hidden().child(
                            div().flex().ml(-shift).child(
                                div().flex_shrink_0().child(StyledText::new(shown).with_highlights(highlights)),
                            ),
                        ),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            window.focus(&this.focus_handle, cx);
                            this.press_text(index, event, window, cx);
                        }),
                    )
                    // Pointed at: a + over its sign, to comment on it.
                    .when(reviewing && row.line.is_some(), |line| line.child(
                        div()
                            .id(("diff-add-comment", index))
                            .absolute()
                            .top_0()
                            .left(cell * 10.0)
                            .w(cell * 3.0)
                            .h_full()
                            .flex()
                            .justify_center()
                            .rounded_sm()
                            .bg(chrome::accent())
                            .text_color(chrome::text_on_accent())
                            .font_weight(FontWeight::BOLD)
                            .cursor_pointer()
                            .invisible()
                            .group_hover("diff-row", |button| button.visible())
                            .child("+")
                            // Lines selected before stay so: it's about them.
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if let Some(anchor) = this.comment_anchor(index) {
                                    this.compose_comment(anchor, None, window, cx);
                                }
                            }))
                    ))
                    .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, window, cx| {
                        this.drag_text(index, event, window, cx);
                    }))
                    .on_mouse_down(MouseButton::Right, cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        let Some(anchor) = this.comment_anchor(index) else { return };
                        cx.stop_propagation();
                        window.focus(&this.focus_handle, cx);
                        this.focus = Focus::Diff;
                        let commit = this.selected_commit().filter(|_| this.whole().is_none());
                        let items = menu::text_menu(this.selected_text().is_some(), commit, Some(anchor));
                        this.open_menu(items, event.position, cx);
                    }))
                    .into_any_element()
            })
            .collect()
    }

    /// The open right-click menu, at the mouse.
    fn render_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.menu.as_ref()?;
        let mut list = div()
            .id("history-menu")
            .flex()
            .flex_col()
            .py_1()
            .min_w(px(260.0))
            .bg(chrome::bar_background())
            .text_color(chrome::bar_text())
            .border_1()
            .border_color(chrome::divider())
            .rounded_md()
            .shadow_lg()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.menu = None;
                cx.notify();
            }));
        for (index, item) in menu.items.iter().enumerate() {
            if item.op.is_none() {
                list = list.child(div().my_1().h(px(1.0)).bg(chrome::divider()));
                continue;
            }
            let highlighted = index == menu.selected;
            list = list.child(
                div()
                    .id(("history-menu-item", index))
                    .px_3()
                    .py(px(2.0))
                    .cursor_pointer()
                    .when(item.danger, |d| d.text_color(chrome::error_text()))
                    .when(highlighted, |d| {
                        d.bg(chrome::accent()).text_color(chrome::text_on_accent())
                    })
                    .hover(|d| d.bg(chrome::divider()))
                    .child(item.label.clone())
                    .on_click(cx.listener(move |this, _, window, cx| this.pick(index, window, cx))),
            );
        }
        Some(
            deferred(
                anchored()
                    .position(menu.position)
                    .snap_to_window_with_margin(px(8.0))
                    .child(list),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }
}

/// A line between two parts of the view, with a wider strip over it that
/// can be dragged (`T` tells the drags apart). Horizontal: a line across,
/// dragged up and down.
pub(super) fn split_handle<T: 'static>(
    id: &'static str,
    horizontal: bool,
    value: T,
) -> impl IntoElement {
    let line = div().flex_shrink_0().relative().bg(chrome::divider());
    let handle = div().id(id).absolute();
    let handle = if horizontal {
        handle.left_0().right_0().top(px(-3.0)).h(px(7.0)).cursor_row_resize()
    } else {
        handle.top_0().bottom_0().left(px(-3.0)).w(px(7.0)).cursor_col_resize()
    };
    let handle = handle.on_drag(value, |_, _, _, cx| {
        cx.stop_propagation();
        cx.new(|_| gpui::Empty)
    });
    if horizontal { line.h(px(1.0)).w_full() } else { line.w(px(1.0)).h_full() }
        .child(deferred(handle))
}

/// Dragging the line under the commit list.
struct ListSplit;
/// Dragging the line left of the files.
pub(super) struct FilesSplit;

impl Render for HistoryView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let text_focused = self.focus_handle.is_focused(window) && self.focus == Focus::Diff;
        let cell = f32::from(CellMetrics::measure(&self.font, window).width);
        if self.review.is_some() && self.text_width.get() > 0.0 {
            self.set_card_columns((self.text_width.get() / cell.max(1.0)) as usize);
        }
        let commits = uniform_list(
            "history-commits",
            self.commits.len(),
            cx.processor(Self::render_commit_rows),
        )
        .track_scroll(&self.list_scroll)
        .size_full();
        let (origin, width) = (self.text_origin.clone(), self.text_width.clone());
        let drawn_width = self.text_width.get();
        self.hscroll.set_sizes(drawn_width, (self.widest + 2) as f32 * cell);
        let bar = scrollbar::horizontal_scrollbar("history-hscrollbar", &self.hscroll, px(0.0), px(0.0));
        let text_panel = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .when(text_focused, |d| d.border_l_2().border_color(chrome::accent()))
            // The last row ends above the bar.
            .when(bar.is_some(), |panel| panel.pb(px(scrollbar::HEIGHT)))
            // Records where the text starts, for mouse positions, and how
            // much of it shows: the bar is drawn again when that changed.
            .child(
                canvas(
                    move |bounds, window, _| {
                        origin.set(bounds.origin);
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
            .child(if self.details.is_none() {
                div()
                    .p_2()
                    .text_color(chrome::hint_text())
                    .child(if self.commits.is_empty() { "No commits" } else { "Loading…" })
                    .into_any_element()
            } else {
                let mut list = uniform_list("history-text", self.text.len(), cx.processor(Self::render_text_rows))
                    .track_scroll(&self.diff_scroll)
                    .with_decoration(DraftBox(cx.entity()))
                    .size_full();
                // A sideways swipe scrolls sideways (below), not down.
                list.style().restrict_scroll_to_axis = Some(true);
                list.into_any_element()
            })
            .children(bar)
            // A touchpad swipe, or Shift + the wheel.
            .on_scroll(cx.listener(|this, event: &gpui::ScrollEvent, window, cx| {
                let before = this.hscroll.offset();
                this.hscroll.scroll_by(-f32::from(event.delta.pixel_delta(window.line_height()).x));
                if this.hscroll.offset() != before {
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    this.focus = Focus::Diff;
                    let has_selection = this.selected_text().is_some();
                    let items = menu::text_menu(
                        has_selection,
                        this.commits.get(this.selected).filter(|_| this.whole().is_none()),
                        None,
                    );
                    this.open_menu(items, event.position, cx);
                }),
            );

        let body = if self.review.is_some() {
            self.render_review_body(text_panel.into_any_element(), window, cx)
        } else {
            // The bottom: text panel | files (the line between them drags).
            let bottom = div()
                .flex()
                .flex_row()
                .flex_grow(1.0 - self.list_share)
                .flex_basis(px(0.0))
                .min_h_0()
                .on_drag_move(cx.listener(|this, event: &DragMoveEvent<FilesSplit>, _, cx| {
                    let right = event.bounds.origin.x + event.bounds.size.width;
                    let width = f32::from(right - event.event.position.x);
                    let most = (f32::from(event.bounds.size.width) * 0.4).max(140.0);
                    this.files_width = width.clamp(140.0, most);
                    cx.notify();
                }))
                .child(text_panel)
                .child(split_handle("history-files-split", false, FilesSplit))
                .child(
                    div()
                        .w(px(self.files_width))
                        // Beside an agent, the text keeps most of the room.
                        .max_w(gpui::relative(0.4))
                        .flex_shrink_0()
                        .h_full()
                        .child(self.render_files(window, cx)),
                );

            // Commits above, the rest below (the line between them drags).
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .on_drag_move(cx.listener(|this, event: &DragMoveEvent<ListSplit>, _, cx| {
                    let height = f32::from(event.bounds.size.height).max(1.0);
                    let share = f32::from(event.event.position.y - event.bounds.origin.y) / height;
                    this.list_share = share.clamp(0.1, 0.9);
                    cx.notify();
                }))
                .child(
                    div()
                        .flex_grow(self.list_share)
                        .flex_basis(px(0.0))
                        .min_h_0()
                        .child(commits),
                )
                .child(split_handle("history-list-split", true, ListSplit))
                .child(bottom)
                .into_any_element()
        };

        let history = div()
            .key_context({
                // Typing a search, filter or name: Ctrl+V pastes there.
                let mut context = gpui::KeyContext::default();
                context.add("HistoryList");
                if self.review.is_some() && self.focus != Focus::Commits {
                    context.add("ReviewFiles");
                }
                if self.is_typing() {
                    context.add("TextArea");
                }
                context
            })
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_action(cx.listener(Self::copy_action))
            .on_action(cx.listener(Self::paste_action))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    // Selected text: a middle click pastes it.
                    if std::mem::take(&mut this.selecting) {
                        crate::primary::set(this.selected_text(), cx);
                    }
                }),
            )
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .text_color(syntax_theme::text())
            .font_family(self.font.family.clone())
            .text_size(self.font.size)
            .child(self.render_review_header(cx).unwrap_or_else(|| self.render_header(cx)))
            .children(self.render_recent_reviews(cx))
            .child(body)
            .children(self.render_menu(cx));
        // The box isn't in the history's key context: Space is text there.
        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(chrome::window_background())
            .child(history)
            .children(self.render_comments(cx))
            .children(self.render_ask())
    }
}
