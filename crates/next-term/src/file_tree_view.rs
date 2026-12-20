//! The sidebar showing the project's files.
//!
//! Wraps an `nt_project::FileTree` (which decides what rows exist) and draws
//! it with GPUI's `uniform_list`, which only builds the rows on screen, so
//! a huge expanded tree costs no more to draw than a small one.
//!
//! Keys (Vim-style, plus arrows), while the tree has focus:
//! - `j` / `k` (or ↓ / ↑): move the selection;
//! - `l` / → : expand a folder; `h` / ← : collapse, or jump to the parent;
//! - Enter: open a file, or expand/collapse a folder;
//! - Escape: go back to the focused pane.
//!
//! Opening a file is reported to the workspace with
//! [`FileTreeEvent::OpenFile`]; the workspace decides where to show it.
//!
//! Changed files are marked as in VS Code: every couple of seconds the
//! tree asks git which files changed (in the background) and colours them
//! with a letter on the right (M modified, A added, U untracked/new,
//! R renamed, ! conflict); folders holding changes get a dot. When that
//! changes, the listed folders are also re-read, so files created by other
//! programs (an agent in a terminal, say) appear without a manual refresh.

use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, Context, EventEmitter, FocusHandle, Focusable, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Rgba, ScrollStrategy, StatefulInteractiveElement as _, Styled as _,
    Task, UniformListScrollHandle, Window, div, px, uniform_list,
};
use nt_project::{EntryKind, FileStatus, FileTree, GitStatus};

use crate::actions::{Activate, Collapse, Dismiss, Expand, SelectNext, SelectPrevious};
use crate::chrome;
use crate::file_colors;
use crate::syntax_theme;

/// Height of one row.
const ROW_HEIGHT: f32 = 22.0;
/// Extra indentation per nesting level.
const INDENT_PER_LEVEL: f32 = 12.0;
/// How often git is asked which files changed.
const STATUS_INTERVAL: Duration = Duration::from_secs(2);

/// What the file tree asks its owner to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileTreeEvent {
    /// Show this file.
    OpenFile(PathBuf),
    /// The user pressed Escape: give focus back to the panes.
    Dismiss,
}

/// The sidebar view.
pub struct FileTreeView {
    /// The rows; `None` if the project folder couldn't be read.
    tree: Option<FileTree>,
    /// Shown instead of the rows when something went wrong.
    error: Option<String>,
    /// Index of the highlighted row.
    selected: usize,
    /// Keyboard focus for this view.
    focus_handle: FocusHandle,
    /// Lets us scroll the list to keep the selected row visible.
    scroll: UniformListScrollHandle,
    /// The changed files, from the last `git status` (`None` outside a
    /// git repository).
    git: Option<GitStatus>,
    /// Keeps the loop that refreshes `git` running.
    _status_watcher: Task<()>,
}

impl EventEmitter<FileTreeEvent> for FileTreeView {}

impl Focusable for FileTreeView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl FileTreeView {
    /// A tree for the project in `root`.
    pub fn new(root: &Path, cx: &mut Context<Self>) -> Self {
        let (tree, error) = match FileTree::open(root) {
            Ok(tree) => (Some(tree), None),
            Err(error) => (None, Some(format!("{error:#}"))),
        };
        Self {
            tree,
            error,
            selected: 0,
            focus_handle: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
            git: None,
            _status_watcher: Self::watch_status(cx),
        }
    }

    /// Every [`STATUS_INTERVAL`], runs `git status` on a background thread
    /// and applies the result. Stops when the view is dropped.
    fn watch_status(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            loop {
                let Ok(root) = this.update(cx, |this, _| this.root().map(Path::to_path_buf)) else {
                    break; // The view is gone.
                };
                if let Some(root) = root {
                    let status = cx
                        .background_executor()
                        .spawn(async move { GitStatus::load(&root) })
                        .await;
                    if this
                        .update(cx, |this, cx| this.apply_status(status, cx))
                        .is_err()
                    {
                        break;
                    }
                }
                cx.background_executor().timer(STATUS_INTERVAL).await;
            }
        })
    }

    /// Takes a new `git status`. If it differs from the last one, files may
    /// have been created or deleted, so the listed folders are re-read too
    /// (keeping the selection on the same path).
    fn apply_status(&mut self, status: Option<GitStatus>, cx: &mut Context<Self>) {
        if status == self.git {
            return;
        }
        self.git = status;
        if let Some(tree) = &mut self.tree {
            let selected_path = tree
                .entries()
                .get(self.selected)
                .map(|entry| entry.path.clone());
            if tree.refresh().is_ok() {
                let entries = tree.entries();
                self.selected = selected_path
                    .and_then(|path| entries.iter().position(|entry| entry.path == path))
                    .unwrap_or(self.selected)
                    .min(entries.len().saturating_sub(1));
            }
        }
        cx.notify();
    }

    /// The colour and marker of a row for its git state: changed files get
    /// a status colour and letter, folders holding changes a dot.
    fn git_decoration(&self, path: &Path, is_folder: bool) -> Option<(Rgba, char)> {
        let git = self.git.as_ref()?;
        if is_folder {
            return git
                .folder_has_changes(path)
                .then(|| (syntax_theme::modified(), '●'));
        }
        let status = git.file(path)?;
        let color = match status {
            FileStatus::Modified | FileStatus::Renamed => syntax_theme::modified(),
            FileStatus::Added | FileStatus::Untracked => syntax_theme::added(),
            FileStatus::Deleted | FileStatus::Conflicted => syntax_theme::removed(),
        };
        Some((color, status.letter()))
    }

    /// How many files changed, as of the last `git status`.
    pub fn change_count(&self) -> usize {
        self.git.as_ref().map_or(0, GitStatus::changed_count)
    }

    /// The project folder shown, if it could be read.
    pub fn root(&self) -> Option<&Path> {
        self.tree.as_ref().map(|tree| tree.root())
    }

    /// Shows a different folder (e.g. the project a terminal moved to).
    pub fn set_root(&mut self, root: &Path, cx: &mut Context<Self>) {
        match FileTree::open(root) {
            Ok(tree) => {
                self.tree = Some(tree);
                self.error = None;
            }
            Err(error) => self.error = Some(format!("{error:#}")),
        }
        self.selected = 0;
        cx.notify();
    }

    /// Expands the folders down to `path` and selects it. Returns false if
    /// it isn't in the tree (outside the project, or ignored).
    pub fn reveal(&mut self, path: &Path, cx: &mut Context<Self>) -> bool {
        let Some(row) = self.tree.as_mut().and_then(|tree| tree.reveal(path)) else {
            return false;
        };
        self.select(row, cx);
        true
    }

    /// Number of visible rows.
    fn row_count(&self) -> usize {
        self.tree.as_ref().map_or(0, |tree| tree.entries().len())
    }

    /// Highlights row `index` and scrolls it into view.
    fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        let count = self.row_count();
        if count == 0 {
            return;
        }
        self.selected = index.min(count - 1);
        self.scroll
            .scroll_to_item(self.selected, ScrollStrategy::Nearest);
        cx.notify();
    }

    /// Runs a tree operation, showing any error it reports.
    fn change_tree(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut FileTree) -> anyhow::Result<()>,
    ) {
        if let Some(tree) = &mut self.tree {
            self.error = change(tree).err().map(|error| format!("{error:#}"));
            cx.notify();
        }
    }

    /// Opens the file in row `index`, or expands/collapses the folder.
    fn activate_row(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(entry) = self
            .tree
            .as_ref()
            .and_then(|tree| tree.entries().get(index))
        else {
            return;
        };
        match entry.kind {
            EntryKind::File => cx.emit(FileTreeEvent::OpenFile(entry.path.clone())),
            EntryKind::Directory => self.change_tree(cx, |tree| tree.toggle(index)),
        }
    }

    // ----- Action handlers --------------------------------------------------

    fn select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        self.select(self.selected + 1, cx);
    }

    fn select_previous(&mut self, _: &SelectPrevious, _: &mut Window, cx: &mut Context<Self>) {
        self.select(self.selected.saturating_sub(1), cx);
    }

    fn activate(&mut self, _: &Activate, _: &mut Window, cx: &mut Context<Self>) {
        self.activate_row(self.selected, cx);
    }

    /// Expands the selected folder; on an expanded folder, moves into it.
    fn expand(&mut self, _: &Expand, _: &mut Window, cx: &mut Context<Self>) {
        let selected = self.selected;
        let Some(entry) = self
            .tree
            .as_ref()
            .and_then(|tree| tree.entries().get(selected))
        else {
            return;
        };
        match (entry.kind, entry.expanded) {
            (EntryKind::Directory, false) => self.change_tree(cx, |tree| tree.expand(selected)),
            (EntryKind::Directory, true) => self.select(selected + 1, cx),
            (EntryKind::File, _) => {}
        }
    }

    /// Collapses the selected folder; otherwise jumps to the parent folder.
    fn collapse(&mut self, _: &Collapse, _: &mut Window, cx: &mut Context<Self>) {
        let selected = self.selected;
        let Some(tree) = &mut self.tree else { return };
        let Some(entry) = tree.entries().get(selected) else {
            return;
        };
        if entry.kind == EntryKind::Directory && entry.expanded {
            tree.collapse(selected);
            cx.notify();
        } else if let Some(parent) = tree.parent_index(selected) {
            self.select(parent, cx);
        }
    }

    fn dismiss(&mut self, _: &Dismiss, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(FileTreeEvent::Dismiss);
    }

    // ----- Rendering --------------------------------------------------------

    /// Builds the rows in `range` (only the visible ones are requested).
    fn render_rows(
        &mut self,
        range: std::ops::Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let Some(tree) = &self.tree else {
            return Vec::new();
        };
        let is_focused = self.focus_handle.is_focused(window);
        let entries = tree.entries();

        range
            .filter_map(|index| entries.get(index).map(|entry| (index, entry)))
            .map(|(index, entry)| {
                let marker = match (entry.kind, entry.expanded) {
                    (EntryKind::Directory, true) => "▾ ",
                    (EntryKind::Directory, false) => "▸ ",
                    (EntryKind::File, _) => "  ",
                };
                let is_selected = index == self.selected;
                // Names are coloured by file type, except on the focused
                // selection, where they must contrast with the accent.
                let is_folder = entry.kind == EntryKind::Directory;
                let kind = file_colors::kind_of(&entry.name, is_folder);
                // A changed file takes its git colour instead (as in VS
                // Code); a folder keeps its own and just gets the dot.
                let decoration = self.git_decoration(&entry.path, is_folder);
                let name_color = match decoration {
                    Some((color, _)) if !is_folder => color,
                    _ => file_colors::color(kind),
                };
                let (background, text) = match (is_selected, is_focused) {
                    (true, true) => (chrome::accent(), chrome::text_on_accent()),
                    (true, false) => (chrome::divider(), name_color),
                    (false, _) => (chrome::bar_background(), name_color),
                };
                let on_accent = is_selected && is_focused;
                div()
                    .id(("file-tree-row", index))
                    .flex()
                    .items_center()
                    .h(px(ROW_HEIGHT))
                    .pl(px(8.0 + INDENT_PER_LEVEL * entry.depth as f32))
                    .pr_2()
                    .bg(background)
                    .text_color(text)
                    .whitespace_nowrap()
                    .child(
                        div()
                            .flex_1()
                            .overflow_hidden()
                            .child(format!("{marker}{}", entry.name)),
                    )
                    // The git letter or dot, at the right edge.
                    .when_some(decoration, |row, (color, letter)| {
                        row.child(
                            div()
                                .flex_shrink_0()
                                .pl_2()
                                .text_color(if on_accent {
                                    chrome::text_on_accent()
                                } else {
                                    color
                                })
                                .child(letter.to_string()),
                        )
                    })
                    // A click selects the row and opens/toggles it.
                    .on_click(cx.listener(move |this, _, window, cx| {
                        window.focus(&this.focus_handle, cx);
                        this.select(index, cx);
                        this.activate_row(index, cx);
                    }))
                    .into_any_element()
            })
            .collect()
    }
}

impl Render for FileTreeView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let project_name = self
            .tree
            .as_ref()
            .and_then(|tree| tree.root().file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let changed_count = self
            .git
            .as_ref()
            .map(GitStatus::changed_count)
            .filter(|count| *count > 0);

        let mut view = div()
            .key_context("FileTree")
            .track_focus(&self.focus_handle)
            .flex()
            .flex_col()
            .size_full()
            .bg(chrome::bar_background())
            .text_xs()
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::select_previous))
            .on_action(cx.listener(Self::activate))
            .on_action(cx.listener(Self::expand))
            .on_action(cx.listener(Self::collapse))
            .on_action(cx.listener(Self::dismiss))
            // Header: the project folder's name.
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_shrink_0()
                    .h(chrome::TITLE_BAR_HEIGHT)
                    .px_2()
                    .justify_between()
                    .text_color(chrome::bar_text())
                    .child(project_name.to_uppercase())
                    .when_some(changed_count, |header, count| {
                        header.child(
                            div()
                                .text_color(syntax_theme::modified())
                                .child(format!("● {count} changed")),
                        )
                    }),
            );

        if let Some(error) = &self.error {
            view = view.child(
                div()
                    .p_2()
                    .text_color(chrome::error_text())
                    .child(error.clone()),
            );
        }

        view.child(
            uniform_list(
                "file-tree",
                self.row_count(),
                cx.processor(Self::render_rows),
            )
            .track_scroll(&self.scroll)
            .flex_1(),
        )
    }
}
