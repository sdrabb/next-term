//! Which notebook the Notes view shows, and what's kept of each: its
//! pinned pages, its unfolded folders, and the page open.
//!
//! - The notebook's name, at the top, lists the notebooks (the ones chosen
//!   here before and Zim's), and has **New notebook…** (a folder made where
//!   you choose) and **Open a folder…**. The choice is kept for every
//!   project and window (in the state folder, `next-term/notebooks.json`).
//! - A notebook whose folder isn't there yet (a clean install, with no
//!   Zim) shows a page that makes it, or another, or opens one.

use std::path::{Path, PathBuf};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, PathPromptOptions,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};

use super::{NotesEvent, NotesView};
use crate::context_menu::MenuEntry;
use crate::notebook::Notebook;
use crate::icons::Icon;
use crate::toast::Toast;
use crate::{chrome, syntax_theme};

/// A command of the notebooks' menu.
#[derive(Debug, Clone, PartialEq, gpui::Action)]
#[action(namespace = notes, no_json)]
pub struct NotebookCommand {
    pub op: NotebookOp,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotebookOp {
    Switch(PathBuf),
    New,
    OpenFolder,
    /// Drop the shown notebook from the list (its files stay), showing
    /// this one.
    Forget(PathBuf),
    OpenInZim,
}

/// `path` with the home folder as `~`.
fn tilde(path: &Path) -> String {
    match dirs::home_dir().and_then(|home| path.strip_prefix(home).ok().map(Path::to_path_buf)) {
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

/// The notebook to show at start: the one last chosen (if its folder is
/// there), else the `notebook` setting, else Zim's.
pub fn starting_root(setting: Option<&str>) -> PathBuf {
    let chosen = nt_session::notebooks_path()
        .and_then(|path| nt_session::load_notebooks(&path).current)
        .filter(|root| root.is_dir());
    chosen.unwrap_or_else(|| super::notebook_root(setting))
}

impl NotesView {
    /// The saved notebooks, changed (and saved) by `change`.
    pub(super) fn update_state(&self, change: impl FnOnce(&mut nt_session::Notebooks)) -> nt_session::Notebooks {
        let Some(path) = &self.state_path else { return nt_session::Notebooks::default() };
        nt_session::update_notebooks(path, change).unwrap_or_else(|error| {
            log::warn!("couldn't save the notebooks: {error:#}");
            nt_session::load_notebooks(path)
        })
    }

    pub(super) fn saved_state(&self) -> nt_session::Notebooks {
        self.state_path.as_ref().map(|path| nt_session::load_notebooks(path)).unwrap_or_default()
    }

    /// This notebook's pinned pages, as saved.
    pub(super) fn saved_pins(&self) -> Vec<String> {
        self.saved_state().pinned.remove(self.notebook.root()).unwrap_or_default()
    }

    /// Which of its folders were unfolded, and whether folders are shown.
    pub(super) fn saved_folders(&self) -> (std::collections::HashSet<String>, bool) {
        let mut state = self.saved_state();
        (state.unfolded.remove(self.notebook.root()).unwrap_or_default().into_iter().collect(), !state.recent_notes)
    }

    /// The page that was open last time in this notebook.
    pub(super) fn saved_open_page(&self) -> Option<String> {
        self.saved_state().open.remove(self.notebook.root())
    }

    /// Saves which pages are pinned, and which is open.
    pub(super) fn save_state(&self) {
        let (root, pins, page) = (self.notebook.root().to_path_buf(), self.pinned.clone(), self.page().map(str::to_string));
        let mut unfolded: Vec<String> = self.unfolded.iter().cloned().collect();
        unfolded.sort();
        self.update_state(|state| {
            state.recent_notes = !self.folders;
            state.unfolded.insert(root.clone(), unfolded);
            if pins.is_empty() {
                state.pinned.remove(&root);
            } else {
                state.pinned.insert(root.clone(), pins);
            }
            match page {
                Some(page) => state.open.insert(root, page),
                None => state.open.remove(&root),
            };
        });
    }

    /// The tasks of the TODO view there was, once: they go to the note
    /// "To do", pinned. Their file stays as it is.
    pub(super) fn copy_old_tasks(&mut self, cx: &mut Context<Self>) {
        if self.state_path.is_none() || self.saved_state().tasks_copied || !self.notebook.root().is_dir() {
            return;
        }
        let tasks = match super::old_tasks::path().map(std::fs::read_to_string) {
            Some(Ok(text)) => super::old_tasks::read(&text),
            _ => Vec::new(),
        };
        if !tasks.is_empty() {
            if let Err(error) = self.add_to_do(&tasks, cx) {
                let toast = Toast::failed(format!("Could not copy your tasks to the notes: {error:#}"));
                return cx.emit(NotesEvent::Toast(toast));
            }
            let count = if tasks.len() == 1 { "your task".to_string() } else { format!("your {} tasks", tasks.len()) };
            cx.emit(NotesEvent::Toast(Toast::done(format!("Copied {count} to the note “{}”", super::TODO))));
        }
        self.update_state(|state| state.tasks_copied = true);
    }

    /// The notebooks to choose from: the shown one, the ones chosen
    /// before, and Zim's (whose folders are there).
    pub fn notebooks(&self) -> Vec<PathBuf> {
        let saved = self.saved_state().known;
        let mut all = vec![self.notebook.root().to_path_buf()];
        for root in saved.into_iter().chain(Notebook::zims().into_iter().filter(|root| root.is_dir())) {
            if !all.contains(&root) {
                all.push(root);
            }
        }
        all
    }

    /// The menu of the view's title.
    pub fn notebook_menu(&self) -> Vec<MenuEntry> {
        let current = self.notebook.root().to_path_buf();
        let notebooks = self.notebooks();
        let mut entries: Vec<MenuEntry> = notebooks
            .iter()
            .map(|root| {
                let mark = if *root == current { "✓ " } else { "    " };
                let name = Notebook::new(root.clone()).name();
                MenuEntry::item(format!("{mark}{name}"), tilde(root), NotebookCommand { op: NotebookOp::Switch(root.clone()) })
            })
            .collect();
        entries.push(MenuEntry::Separator);
        entries.push(MenuEntry::item("New notebook…", "", NotebookCommand { op: NotebookOp::New }));
        entries.push(MenuEntry::item("Open a folder as a notebook…", "", NotebookCommand { op: NotebookOp::OpenFolder }));
        // Zim's own come back by themselves: only ours can be dropped.
        if !Notebook::zims().contains(&current)
            && let Some(other) = notebooks.iter().find(|root| **root != current)
        {
            let name = Notebook::new(current.clone()).name();
            entries.push(MenuEntry::item(
                format!("Remove {name} from this list"),
                "",
                NotebookCommand { op: NotebookOp::Forget(other.clone()) },
            ));
        }
        if super::zim_installed() && current.is_dir() {
            entries.push(MenuEntry::Separator);
            entries.push(MenuEntry::item("Open in Zim", "", NotebookCommand { op: NotebookOp::OpenInZim }));
        }
        entries
    }

    pub(super) fn notebook_command(&mut self, command: &NotebookCommand, window: &mut Window, cx: &mut Context<Self>) {
        match command.op.clone() {
            NotebookOp::Switch(root) => self.switch_notebook(root, window, cx),
            NotebookOp::New => self.new_notebook(window, cx),
            NotebookOp::OpenFolder => self.open_notebook_folder(window, cx),
            NotebookOp::Forget(next) => {
                let gone = self.notebook.root().to_path_buf();
                self.update_state(|state| {
                    state.known.retain(|root| *root != gone);
                    state.pinned.remove(&gone);
                    state.unfolded.remove(&gone);
                });
                let name = self.notebook.name();
                self.switch_notebook(next, window, cx);
                cx.emit(NotesEvent::Toast(Toast::done(format!("Removed {name} from the list (its files are still in {})", tilde(&gone)))));
            }
            NotebookOp::OpenInZim => self.open_in_zim(None, cx),
        }
    }

    /// Shows the notebook in folder `root` (made if it isn't there yet:
    /// see [`Self::make_notebook`]).
    pub fn switch_notebook(&mut self, root: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if root.as_path() != self.notebook.root() {
            self.leave_page(cx);
            self.notebook = Notebook::new(root.clone());
            self.notes.clear();
            self.clear_search();
            self.input = None;
            self.confirm_delete = None;
        }
        self.update_state(|state| {
            state.current = Some(root.clone());
            if !state.known.contains(&root) {
                state.known.push(root.clone());
            }
        });
        self.pinned = self.saved_pins();
        (self.unfolded, self.folders) = self.saved_folders();
        self.shown(window, cx);
        self.focus_box(window, cx);
        cx.notify();
    }

    /// Makes a notebook in folder `root` (with Zim's `notebook.zim`; a
    /// folder that's there is left as it is) and shows it.
    pub fn make_notebook(&mut self, root: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        match Notebook::new(root.clone()).ensure() {
            Ok(()) => {
                self.switch_notebook(root.clone(), window, cx);
                cx.emit(NotesEvent::Toast(Toast::done(format!(
                    "Notebook {} is ready",
                    tilde(&root)
                ))));
            }
            Err(error) => cx.emit(NotesEvent::Toast(Toast::failed(format!("Could not make the notebook: {error:#}")))),
        }
    }

    /// New notebook…: a folder made where you choose.
    pub fn new_notebook(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"));
        let notebooks = home.join("Notebooks");
        let folder = if notebooks.is_dir() { notebooks } else { home };
        let chosen = cx.prompt_for_new_path(&folder, Some("Notes"));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(root))) = chosen.await else { return };
            this.update_in(cx, |this, window, cx| this.make_notebook(root, window, cx)).ok();
        })
        .detach();
    }

    /// Open a folder as a notebook…: Zim's folders of pages, or any.
    pub fn open_notebook_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open notebook".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else { return };
            let Some(root) = paths.into_iter().next() else { return };
            this.update_in(cx, |this, window, cx| this.switch_notebook(root, window, cx)).ok();
        })
        .detach();
    }

    /// The view's title: the notebook's name, a click lists them all.
    pub(super) fn render_notebook_title(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("notes-notebook")
            .flex()
            .min_w_0()
            .h(px(28.0))
            .px_2()
            .gap_1p5()
            .items_center()
            .rounded_md()
            .cursor_pointer()
            .hover(|name| name.bg(chrome::divider()))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(chrome::text())
            .child(div().min_w_0().truncate().child(self.notebook.name()))
            .child(Icon::ChevronDown.draw_sized(chrome::hint_text(), 12.0))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.focus_box(window, cx);
                    cx.emit(NotesEvent::NotebookMenu(event.position));
                }),
            )
            .into_any_element()
    }

    /// A notebook whose folder isn't there yet: make it, or choose another.
    pub(super) fn render_no_notebook(&self, cx: &mut Context<Self>) -> AnyElement {
        let root = self.notebook.root().to_path_buf();
        let others: Vec<PathBuf> = self.notebooks().into_iter().filter(|other| *other != root && other.is_dir()).collect();
        div()
            .flex()
            .flex_col()
            .flex_1()
            .gap_3()
            .p_6()
            .text_color(syntax_theme::text())
            .child(div().text_size(px(20.0)).font_weight(gpui::FontWeight::BOLD).child("No notebook yet"))
            .child(div().text_color(chrome::hint_text()).child(
                "Notes keeps pages in a notebook: a folder of text files in Zim's format (Zim can open it too). \
                 Make one, or open a folder that has one.",
            ))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(chrome::primary_button("notes-make-here", format!("Make {}", tilde(&root))).h(px(32.0)).on_click(cx.listener({
                        let root = root.clone();
                        move |this, _, window, cx| this.make_notebook(root.clone(), window, cx)
                    })))
                    .child(
                        chrome::button("notes-make-elsewhere", "New notebook somewhere else…").h(px(32.0))
                            .on_click(cx.listener(|this, _, window, cx| this.new_notebook(window, cx))),
                    )
                    .child(
                        chrome::button("notes-open-folder", "Open a folder…").h(px(32.0))
                            .on_click(cx.listener(|this, _, window, cx| this.open_notebook_folder(window, cx))),
                    ),
            )
            .when(!others.is_empty(), |page| {
                page.child(div().pt_2().text_color(chrome::hint_text()).child("Or one you have:")).children(
                    others.into_iter().enumerate().map(|(index, other)| {
                        let name = Notebook::new(other.clone()).name();
                        div()
                            .id(("notes-other-notebook", index))
                            .cursor_pointer()
                            .text_color(chrome::accent())
                            .child(format!("{name}  ({})", tilde(&other)))
                            .on_click(cx.listener(move |this, _, window, cx| this.switch_notebook(other.clone(), window, cx)))
                    }),
                )
            })
            .into_any_element()
    }
}
