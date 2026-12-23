//! Who wrote each line: a column left of the line numbers with the commit,
//! the author and the age (`SPC g b`). A click on it opens the History view
//! on that commit, at the line; `SPC g w` does the same for the cursor's
//! line, without the column.
//!
//! Git is asked about the last commit's version of the file only. Which
//! lines of the text are still those, and which were changed since ("Not
//! committed yet"), is known from the git marks (`line_changes`), so the
//! column follows the text while it's edited.

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Context, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Pixels,
    Rgba, StatefulInteractiveElement as _, Styled as _, Task, Window, div, px,
};
use nt_editor::git_head_text;
use nt_git::{Blame, Repository};

use super::{EditorView, EditorViewEvent, GIT_BASE_INTERVAL};
use crate::actions::{ShowLineChange, ToggleBlame};
use crate::chrome;
use crate::font::CellMetrics;
use crate::history::ago;
use crate::syntax_theme;
use crate::workspace::TabTooltip;

/// The column's width in characters, and in a narrow pane (without the
/// commit's id).
const COLUMNS: usize = 31;
const NARROW_COLUMNS: usize = 21;
/// Below this many characters a pane is narrow.
const NARROW_PANE: f32 = 100.0;

/// The commit that wrote a line, to show it in the History view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineOrigin {
    /// The repository's folder.
    pub root: PathBuf,
    pub commit: String,
    /// The file and the line (from 1) as they were in that commit.
    pub path: String,
    pub line: usize,
}

/// The column, while it's shown.
pub(super) struct BlameColumn {
    /// What git said of the file in `git_base`, and its repository.
    blame: Option<(PathBuf, Blame)>,
    /// Asks git, and again after each commit, checkout, ...
    _task: Task<()>,
}

/// Where a line of the text comes from.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    /// This one of the commits, as its line N.
    Commit(usize, usize),
    /// Changed since the last commit.
    Uncommitted,
    /// Git hasn't answered yet, or it's the empty line after the last.
    Unknown,
}

impl EditorView {
    /// Whether the column is on.
    pub fn shows_blame(&self) -> bool {
        self.blame.is_some()
    }

    /// `SPC g b`: shows the column, or hides it.
    pub(super) fn toggle_blame(&mut self, _: &ToggleBlame, _: &mut Window, cx: &mut Context<Self>) {
        if self.blame.take().is_none() {
            if self.git_base.is_none() {
                return self.set_message("No blame: the file isn't in a git repository".into(), cx);
            }
            // The column is beside the text: back to it.
            self.leave_analyze();
            self.diff_view = None;
            self.start_blame(cx);
        }
        cx.notify();
    }

    /// The file or its git version is another one: what git said is old.
    pub(super) fn restart_blame(&mut self, cx: &mut Context<Self>) {
        if self.blame.is_some() {
            self.start_blame(cx);
        }
    }

    fn start_blame(&mut self, cx: &mut Context<Self>) {
        let path = self.path.clone();
        let task = cx.spawn(async move |this, cx| {
            let mut head = None;
            loop {
                let (path, last) = (path.clone(), head.clone());
                let read = cx.background_executor().spawn(async move {
                    let (repo, relative) = Repository::of_file(&path)?;
                    let head = repo.head_id();
                    if last.as_ref() == Some(&head) {
                        return Ok(None);
                    }
                    let base = git_head_text(&path);
                    // A new file has no lines in git yet.
                    let blame = match &base {
                        Some(text) if !text.is_empty() => repo.blame(&relative, None)?,
                        _ => Blame::default(),
                    };
                    anyhow::Ok(Some((head, base, repo.root().to_path_buf(), blame)))
                });
                let result = read.await;
                let go_on = this.update(cx, |view, cx| match result {
                    Ok(None) => true,
                    Ok(Some((id, base, root, blame))) => {
                        head = Some(id);
                        view.set_git_base(base, cx);
                        if let Some(column) = &mut view.blame {
                            column.blame = Some((root, blame));
                        }
                        cx.notify();
                        true
                    }
                    Err(error) => {
                        view.blame = None;
                        view.notify_file(format!("No blame: {error:#}"), true, cx);
                        false
                    }
                });
                if !matches!(go_on, Ok(true)) {
                    break;
                }
                cx.background_executor().timer(GIT_BASE_INTERVAL).await;
            }
        });
        self.blame = Some(BlameColumn { blame: None, _task: task });
    }

    fn source(&self, line: usize) -> Source {
        let Some((_, blame)) = self.blame.as_ref().and_then(|column| column.blame.as_ref()) else {
            return Source::Unknown;
        };
        match self.line_changes.old_line(line) {
            None => Source::Uncommitted,
            Some(old) => blame.lines.get(old).map_or(Source::Unknown, |origin| Source::Commit(origin.commit, origin.line)),
        }
    }

    // ----- To the History view ----------------------------------------------------------

    /// `SPC g w`, or the menu's entry for the line that was clicked: the
    /// change that wrote it, in History.
    pub(super) fn show_line_change(&mut self, action: &ShowLineChange, _: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else { return };
        let line = action.0.unwrap_or(editor.cursor().line);
        if self.git_base.is_none() {
            return self.notify_file("The file isn't in a git repository".into(), true, cx);
        }
        let Some(old) = self.line_changes.old_line(line) else {
            return self.notify_file(format!("Line {} isn't committed yet", line + 1), true, cx);
        };
        let path = self.path.clone();
        let work = cx.background_executor().spawn(async move {
            let (repo, relative) = Repository::of_file(&path)?;
            let blame = repo.blame(&relative, Some(old + 1))?;
            let origin = blame.lines.first().ok_or_else(|| anyhow::anyhow!("git doesn't know this line"))?;
            let commit = &blame.commits[origin.commit];
            anyhow::Ok(LineOrigin {
                root: repo.root().to_path_buf(),
                commit: commit.id.clone(),
                path: commit.path.clone(),
                line: origin.line,
            })
        });
        self._line_change = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |view, cx| match result {
                Ok(origin) => cx.emit(EditorViewEvent::ShowLineChange(origin)),
                Err(error) => view.notify_file(format!("Line {}: {error:#}", line + 1), true, cx),
            });
        }));
    }

    /// A click on the column.
    fn open_blamed(&mut self, line: usize, cx: &mut Context<Self>) {
        let Source::Commit(commit, at) = self.source(line) else { return };
        let Some((root, blame)) = self.blame.as_ref().and_then(|column| column.blame.as_ref()) else { return };
        let commit = &blame.commits[commit];
        cx.emit(EditorViewEvent::ShowLineChange(LineOrigin {
            root: root.clone(),
            commit: commit.id.clone(),
            path: commit.path.clone(),
            line: at,
        }));
    }

    // ----- Drawing ------------------------------------------------------------------------

    /// The column's width in characters (0: it's off).
    pub(super) fn blame_columns(&self) -> usize {
        let area = self.area_width.get();
        match &self.blame {
            None => 0,
            Some(_) if area > 0.0 && area < NARROW_PANE * self.cell_width => NARROW_COLUMNS,
            Some(_) => COLUMNS,
        }
    }

    pub(super) fn blame_width(&self, metrics: CellMetrics) -> Pixels {
        metrics.width * self.blame_columns() as f32
    }

    /// The column beside line `line`. Of lines in a row from one commit only
    /// the first says which; `first` is the first one on screen.
    pub(super) fn render_blame(
        &self,
        line: usize,
        first: bool,
        metrics: CellMetrics,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let column = self.blame.as_ref()?;
        let source = self.source(line);
        let starts = line == 0 || !same_block(self.source(line - 1), source);
        let at_cursor = self.editor.as_ref().map(|editor| self.source(editor.cursor().line));
        // The other lines of the commit that wrote the cursor's.
        let lit = matches!(source, Source::Commit(..)) && at_cursor.is_some_and(|cursor| same_block(cursor, source));

        let cell = div()
            .id(("blame", line))
            .flex()
            .size_full()
            .overflow_hidden()
            .text_color(if lit { chrome::bar_text() } else { chrome::hint_text() })
            .when(lit, |cell| cell.bg(syntax_theme::current_line()))
            .when(starts && line > 0, |cell| cell.border_t_1().border_color(chrome::divider()));
        let cell = match (source, &column.blame) {
            (Source::Commit(index, _), Some((_, blame))) => {
                let commit = &blame.commits[index];
                let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_secs() as i64);
                let age = ago(commit.time, now);
                let id: String = commit.id.chars().take(8).collect();
                let tooltip = format!("{}\n{}, {age} · {id}\nClick: open it in History", commit.summary, commit.author);
                let strip = div().flex_shrink_0().w(px(3.0)).h_full().bg(age_color(commit.time, now));
                cell.child(strip)
                    .when(starts || first, |cell| {
                        cell.child(
                            div()
                                .flex()
                                .flex_1()
                                .min_w_0()
                                .gap(metrics.width)
                                .px(metrics.width)
                                .when(self.blame_columns() == COLUMNS, |label| label.child(div().flex_shrink_0().child(id)))
                                .child(div().flex_1().min_w_0().truncate().child(commit.author.clone()))
                                .child(div().flex_shrink_0().child(age)),
                        )
                    })
                    .cursor_pointer()
                    .hover(|cell| cell.bg(chrome::divider()))
                    .tooltip(move |_, cx| cx.new(|_| TabTooltip(tooltip.clone())).into())
                    .on_click(cx.listener(move |this, _, _, cx| this.open_blamed(line, cx)))
            }
            (Source::Uncommitted, _) if starts || first => {
                cell.child(div().pl(metrics.width + px(3.0)).italic().child("Not committed yet"))
            }
            _ => cell,
        };
        Some(
            div()
                .flex_shrink_0()
                .w(self.blame_width(metrics))
                .h_full()
                // It isn't a click in the text: the cursor stays.
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        window.focus(&this.focus_handle, cx);
                        cx.emit(EditorViewEvent::Focused);
                    }),
                )
                .child(cell)
                .into_any_element(),
        )
    }
}

/// Whether two lines are from the same commit.
fn same_block(a: Source, b: Source) -> bool {
    match (a, b) {
        (Source::Commit(a, _), Source::Commit(b, _)) => a == b,
        _ => a == b,
    }
}

/// The newer, the brighter.
fn age_color(time: i64, now: i64) -> Rgba {
    let a = match (now - time) / 86_400 {
        ..7 => 1.0,
        ..30 => 0.75,
        ..180 => 0.5,
        ..730 => 0.3,
        _ => 0.15,
    };
    Rgba { a, ..chrome::accent() }
}
