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

use std::path::{Path, PathBuf};

use gpui::{
    App, Context, EventEmitter, FocusHandle, Focusable, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, ScrollStrategy, StatefulInteractiveElement as _, Styled as _,
    UniformListScrollHandle, Window, div, px, uniform_list,
};
use nt_project::{EntryKind, FileTree};

use crate::actions::{Activate, Collapse, Dismiss, Expand, SelectNext, SelectPrevious};
use crate::chrome;
use crate::file_colors;

/// Height of one row.
const ROW_HEIGHT: f32 = 22.0;
/// Extra indentation per nesting level.
const INDENT_PER_LEVEL: f32 = 12.0;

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
        }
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
                let kind = file_colors::kind_of(&entry.name, entry.kind == EntryKind::Directory);
                let (background, text) = match (is_selected, is_focused) {
                    (true, true) => (chrome::accent(), chrome::text_on_accent()),
                    (true, false) => (chrome::divider(), file_colors::color(kind)),
                    (false, _) => (chrome::bar_background(), file_colors::color(kind)),
                };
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
                    .child(format!("{marker}{}", entry.name))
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
                    .text_color(chrome::bar_text())
                    .child(project_name.to_uppercase()),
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
