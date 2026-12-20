//! The sidebar's "Changes" list, as VS Code's Source Control: every file
//! git sees as changed (from the tree's regular `git status`), with its
//! letter. Enter or a click opens the file; `=` or the row's ± opens it
//! with the diff against the last commit; Tab (or the header) switches back to the files.

use std::path::{Path, PathBuf};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Context, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, ScrollStrategy,
    StatefulInteractiveElement as _, Styled as _, Window, div, px, uniform_list,
};
use nt_project::FileStatus;

use super::{FileTreeEvent, FileTreeView, ROW_HEIGHT};
use crate::{chrome, file_colors};

impl FileTreeView {
    /// The changed files under the project folder, sorted by path.
    pub(super) fn changed_files(&self) -> Vec<(PathBuf, FileStatus)> {
        let Some(root) = self.root() else { return Vec::new() };
        self.git
            .as_ref()
            .map(|git| git.files().into_iter().filter(|(path, _)| path.starts_with(root)).collect())
            .unwrap_or_default()
    }

    /// Shows the changed files (`true`) or the folders.
    pub fn show_changes(&mut self, on: bool, cx: &mut Context<Self>) {
        self.changes_mode = on;
        self.menu = None;
        let count = self.changed_files().len();
        self.change_selected = self.change_selected.min(count.saturating_sub(1));
        cx.notify();
    }

    pub(super) fn select_change(&mut self, index: usize, cx: &mut Context<Self>) {
        let count = self.changed_files().len();
        if count == 0 {
            return;
        }
        self.change_selected = index.min(count - 1);
        self.change_scroll.scroll_to_item(self.change_selected, ScrollStrategy::Nearest);
        cx.notify();
    }

    /// The selected changed file.
    pub(super) fn selected_change(&self) -> Option<(PathBuf, FileStatus)> {
        self.changed_files().into_iter().nth(self.change_selected)
    }

    /// Opens changed file `index`, with its diff if `diff`. A deleted file
    /// can't be opened; an untracked folder is shown in the tree.
    pub(super) fn open_change(&mut self, index: usize, diff: bool, cx: &mut Context<Self>) {
        let Some((path, status)) = self.changed_files().into_iter().nth(index) else { return };
        if status == FileStatus::Deleted || !path.exists() {
            self.message = Some(("Deleted: nothing to open (the Changes view, F9, shows what was removed)".into(), false));
            return cx.notify();
        }
        if path.is_dir() {
            self.show_changes(false, cx);
            self.reveal(&path, cx);
            return;
        }
        cx.emit(if diff { FileTreeEvent::OpenDiff(path) } else { FileTreeEvent::OpenFile(path) });
    }

    /// The list, or a line saying there's nothing to show.
    pub(super) fn render_changes(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let count = self.changed_files().len();
        if count == 0 {
            let text = if self.git.is_some() { "No changes since the last commit" } else { "Not a git repository" };
            return div().p_2().text_color(chrome::hint_text()).child(text).into_any_element();
        }
        uniform_list("changed-files", count, cx.processor(Self::render_change_rows))
            .track_scroll(&self.change_scroll)
            .flex_1()
            .into_any_element()
    }

    fn render_change_rows(
        &mut self,
        range: std::ops::Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let Some(root) = self.root().map(Path::to_path_buf) else { return Vec::new() };
        let files = self.changed_files();
        let is_focused = self.focus_handle.is_focused(window);
        range
            .filter_map(|index| files.get(index).map(|file| (index, file)))
            .map(|(index, (path, status))| {
                let name = path.file_name().map_or_else(String::new, |name| name.to_string_lossy().into_owned());
                let folder = path
                    .parent()
                    .and_then(|parent| parent.strip_prefix(&root).ok())
                    .map(|folder| folder.display().to_string())
                    .unwrap_or_default();
                let color = self
                    .git_decoration(path, path.is_dir())
                    .map_or_else(|| file_colors::color(file_colors::kind_of(&name, false)), |(color, _)| color);
                let on_accent = index == self.change_selected && is_focused;
                let (background, text, faint) = match (index == self.change_selected, is_focused) {
                    (true, true) => (chrome::accent(), chrome::text_on_accent(), chrome::text_on_accent()),
                    (true, false) => (chrome::divider(), color, chrome::hint_text()),
                    (false, _) => (chrome::bar_background(), color, chrome::hint_text()),
                };
                let deleted = *status == FileStatus::Deleted;
                div()
                    .id(("changed-file", index))
                    .flex()
                    .items_center()
                    .gap_2()
                    .h(px(ROW_HEIGHT))
                    .px_2()
                    .bg(background)
                    .whitespace_nowrap()
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_color(text)
                            .when(deleted, |name| name.line_through())
                            .child(name),
                    )
                    .child(div().flex_1().min_w_0().overflow_hidden().text_color(faint).child(folder))
                    // "±": open with the diff (as `=`).
                    .when(!deleted && !path.is_dir(), |row| {
                        row.child(
                            div()
                                .id(("changed-file-diff", index))
                                .flex_shrink_0()
                                .px_1()
                                .rounded_sm()
                                .text_color(faint)
                                .hover(|style| style.bg(chrome::divider()).text_color(chrome::bar_text()))
                                .child("±")
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    window.focus(&this.focus_handle, cx);
                                    this.select_change(index, cx);
                                    this.open_change(index, true, cx);
                                })),
                        )
                    })
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_color(if on_accent { chrome::text_on_accent() } else { color })
                            .child(status.letter().to_string()),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        window.focus(&this.focus_handle, cx);
                        this.select_change(index, cx);
                        this.open_change(index, false, cx);
                    }))
                    .into_any_element()
            })
            .collect()
    }
}
