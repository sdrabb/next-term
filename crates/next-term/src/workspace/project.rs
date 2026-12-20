//! The project commands (Spacemacs' `SPC p` group): switching project,
//! finding folders, recent files, the project's open files, a terminal at
//! the project root.
//!
//! "The project" is the folder the Code view works in (`project_root`):
//! the file tree, the file finder and project search all start there. It
//! follows the terminal into other git repositories, and `SPC p p`
//! switches it explicitly.
//!
//! Recently used projects and files are remembered app-wide in
//! [`nt_session::Recent`], saved whenever they change.

use std::path::{Path, PathBuf};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Context, FontWeight, Focusable as _, InteractiveElement as _, IntoElement as _,
    ParentElement as _, PathPromptOptions, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use nt_project::project_root_of;
use nt_workspace::ViewKind;

use super::{PaneView, Workspace};
use crate::actions::{
    CloseProjectFiles, FindFolder, OpenFile, OpenFolder, ProjectBuffers, ProjectTerminal,
    ProjectTree, RecentFiles, RecentFilesEverywhere, RefreshProject, SwitchProject,
};
use crate::chrome;
use crate::picker::Picker;

impl Workspace {
    // ----- Remembering --------------------------------------------------------

    /// Changes the recent projects/files with `change`, and saves them.
    pub(super) fn remember(&mut self, change: impl FnOnce(&mut nt_session::Recent)) {
        change(&mut self.recent);
        if let Some(path) = nt_session::Recent::path()
            && let Err(error) = self.recent.save(&path)
        {
            log::warn!("could not save the recent projects/files: {error:#}");
        }
    }

    /// Makes `root` the project: the file tree, finder and search start
    /// there from now on.
    pub(super) fn set_project_root(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        self.file_tree
            .update(cx, |tree, cx| tree.set_root(&root, cx));
        self.remember(|recent| recent.add_project(&root));
        self.project_root = root;
        // The new tree shows the focused file again.
        self.tree_synced = None;
        // The TODO view (and the bar's overdue count) follow the project.
        let todo_root = nt_project::project_root_of(&self.project_root);
        self.todo.update(cx, |todo, cx| todo.set_root(&todo_root, cx));
    }

    /// Shows `folder` in the Code view's file tree, and focuses the tree.
    pub(super) fn reveal_in_tree(
        &mut self,
        folder: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.views.show(ViewKind::Code);
        self.file_tree_visible = true;
        self.file_tree
            .update(cx, |tree, cx| tree.reveal(folder, cx));
        window.focus(&self.file_tree.focus_handle(cx), cx);
        window.set_window_title(&self.display_path(folder));
        cx.notify();
    }

    // ----- The project header (top of the Code view's tree) --------------------

    /// The project's name and git branch, with a ▾: a click lists the
    /// recent projects to switch to (and "Open folder…").
    pub(super) fn render_project_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let root = &self.project_root;
        let name = root
            .file_name()
            .map_or_else(|| root.display().to_string(), |name| name.to_string_lossy().into_owned());
        let branch = self.file_tree.read(cx).branch().map(str::to_string);
        div()
            .id("project-header")
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_2()
            .h(px(30.0))
            .px_2()
            .border_b_1()
            .border_color(chrome::divider())
            .bg(chrome::bar_background())
            .cursor_pointer()
            .hover(|style| style.bg(chrome::divider()))
            .tooltip({
                let text = format!("{} · click to switch project", root.display());
                move |_, cx| cx.new(|_| super::TabTooltip(text.clone())).into()
            })
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::BOLD)
                    .text_color(chrome::bar_text())
                    .child(name),
            )
            .when_some(branch, |header, branch| {
                header.child(
                    div()
                        .min_w_0()
                        .flex_shrink(1.0)
                        .truncate()
                        .text_sm()
                        .text_color(chrome::hint_text())
                        .child(format!("⎇ {branch}")),
                )
            })
            .child(div().flex_1())
            .child(div().flex_shrink_0().text_color(chrome::hint_text()).child("▾"))
            .on_click(cx.listener(|this, _, window, cx| this.show_project_list(window, cx)))
            .into_any_element()
    }

    /// The header's list: the current project, the other recent ones, and
    /// "Open folder…".
    pub(super) fn show_project_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.project_root.clone();
        let others = self
            .recent
            .existing_projects()
            .into_iter()
            .filter(|project| *project != current)
            .collect();
        let picker = cx.new(|cx| Picker::project_list(current, others, cx));
        self.show_picker_entity(picker, window, cx);
    }

    // ----- SPC p commands -------------------------------------------------------

    /// `SPC p p`: choose another recently used project.
    pub(super) fn switch_project(
        &mut self,
        _: &SwitchProject,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = self.project_root.clone();
        let projects = self
            .recent
            .existing_projects()
            .into_iter()
            .filter(|project| *project != current)
            .collect();
        let picker = cx.new(|cx| Picker::projects(projects, cx));
        self.show_picker_entity(picker, window, cx);
    }

    /// A project was chosen in `SPC p p`: switch to it and, as Spacemacs
    /// does, go straight on to finding a file in it.
    pub(super) fn open_project(
        &mut self,
        root: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_project_root(root.clone(), cx);
        self.reveal_in_tree(&root, window, cx);
        let picker = cx.new(|cx| Picker::files(root, cx));
        self.show_picker_entity(picker, window, cx);
    }

    // ----- Opening any file or folder (the "Open" menu) ------------------------

    /// `SPC p o` / "Open folder…": picks a folder with the system's file
    /// chooser and makes it the project, shown in the Code view's tree.
    pub(super) fn open_folder(&mut self, _: &OpenFolder, window: &mut Window, cx: &mut Context<Self>) {
        self.choose_path(true, window, cx);
    }

    /// `SPC f o` / "Open file…": picks a file with the system's file
    /// chooser and opens it; its project (git root, or its folder) becomes
    /// the project if it's outside the current one.
    pub(super) fn open_file_dialog(
        &mut self,
        _: &OpenFile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.choose_path(false, window, cx);
    }

    /// Asks the system for a folder (`directory`) or a file, then opens it.
    /// Cancelling changes nothing.
    fn choose_path(&mut self, directory: bool, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: !directory,
            directories: directory,
            multiple: false,
            prompt: Some("Open".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = chosen.await;
            this.update_in(cx, |this, window, cx| match result {
                Ok(Ok(Some(paths))) => {
                    if let Some(path) = paths.into_iter().next() {
                        this.open_path(path, window, cx);
                    }
                }
                Ok(Ok(None)) | Err(_) => {} // Cancelled.
                Ok(Err(error)) => {
                    this.error = Some(format!("Could not show the file chooser: {error:#}"));
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Opens a chosen folder (as the project) or file (in the Code view).
    pub(super) fn open_path(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.hide_changes(window, cx);
        self.error = None;
        if path.is_dir() {
            self.set_project_root(path.clone(), cx);
            self.reveal_in_tree(&path, window, cx);
            return;
        }
        if !path.starts_with(&self.project_root) {
            let folder = path.parent().unwrap_or(&path);
            self.set_project_root(project_root_of(folder), cx);
        }
        self.open_file(path, window, cx);
    }

    /// `SPC p d`: find a folder of the project and show it in the tree.
    pub(super) fn find_folder(
        &mut self,
        _: &FindFolder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let root = self.project_root.clone();
        let picker = cx.new(|cx| Picker::folders(root, cx));
        self.show_picker_entity(picker, window, cx);
    }

    /// `SPC p r`: files of this project opened recently.
    pub(super) fn recent_files(
        &mut self,
        _: &RecentFiles,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let root = self.project_root.clone();
        let files = self.recent.files_in(&root);
        let picker = cx.new(|cx| Picker::recent_files(root, files, cx));
        self.show_picker_entity(picker, window, cx);
    }

    /// `SPC f r`: recently opened files of every project.
    pub(super) fn recent_files_everywhere(
        &mut self,
        _: &RecentFilesEverywhere,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let files = self.recent.existing_files();
        let picker = cx.new(|cx| Picker::recent_files_everywhere(files, cx));
        self.show_picker_entity(picker, window, cx);
    }

    /// `SPC p b`: the open files of this project.
    pub(super) fn project_buffers(
        &mut self,
        _: &ProjectBuffers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let root = self.project_root.clone();
        self.show_buffers(Some(&root), window, cx);
    }

    /// `SPC p t`: the file tree, at the project's top folder.
    pub(super) fn project_tree(
        &mut self,
        _: &ProjectTree,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let root = self.project_root.clone();
        self.reveal_in_tree(&root, window, cx);
    }

    /// `SPC p '`: a new terminal tab at the project root, in the Terminals
    /// view (handy to start an agent on the project).
    pub(super) fn project_terminal(
        &mut self,
        _: &ProjectTerminal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let root = self.project_root.clone();
        let Some(pane) = self.spawn_terminal(Some(&root), None, window, cx) else {
            return cx.notify();
        };
        self.views.show(ViewKind::Terminals);
        self.views.open_tab(ViewKind::Terminals, pane);
        self.focus_active_pane(window, cx);
    }

    /// `SPC p k`: closes every open file of the project, except those with
    /// unsaved changes (they stay open, so nothing is lost).
    pub(super) fn close_project_files(
        &mut self,
        _: &CloseProjectFiles,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let to_close: Vec<_> = self
            .panes
            .iter()
            .filter_map(|(id, pane)| match &pane.view {
                PaneView::Editor(view) => {
                    let view = view.read(cx);
                    let closable =
                        view.path().starts_with(&self.project_root) && !view.is_modified();
                    closable.then_some(*id)
                }
                PaneView::Terminal(_) => None,
            })
            .collect();
        for id in to_close {
            // Not `close_pane`: that quits when nothing is left, but here
            // the Code view simply falls back to its file tree.
            self.views.remove_pane(id);
            self.panes.remove(&id);
        }
        self.focus_active_pane(window, cx);
    }

    /// `SPC p I`: re-reads the project's folders (after files were added or
    /// removed outside next-term).
    pub(super) fn refresh_project(
        &mut self,
        _: &RefreshProject,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let root = self.project_root.clone();
        self.file_tree
            .update(cx, |tree, cx| tree.set_root(&root, cx));
        cx.notify();
    }
}
