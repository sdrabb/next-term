//! Which notebook the Notes view shows, and the tabs of its pages.
//!
//! - The sidebar's title is the notebook's name: a click lists the
//!   notebooks (the ones chosen here before and Zim's), and has **New
//!   notebook…** (a folder made where you choose) and **Open a folder…**.
//!   The choice is kept for every project and window (in the state
//!   folder, `next-term/notebooks.json`), with each notebook's tabs.
//! - A notebook whose folder isn't there yet (a clean install, with no
//!   Zim) shows a page that makes it, or another, or opens one.
//! - Pages opened get a tab above the page, as Zim's path bar of recent
//!   pages: a click goes back to one, × (or a middle click) closes it,
//!   Ctrl+PageDown / Ctrl+PageUp go to the next / previous.

use std::path::{Path, PathBuf};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, PathPromptOptions,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};

use super::{NotesEvent, NotesView};
use crate::context_menu::MenuEntry;
use crate::notebook::Notebook;
use crate::toast::Toast;
use crate::{chrome, syntax_theme};

/// The most tabs kept: past this the first one (not the open page) goes.
const MAX_TABS: usize = 12;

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
    fn update_state(&self, change: impl FnOnce(&mut nt_session::Notebooks)) -> nt_session::Notebooks {
        let Some(path) = &self.state_path else { return nt_session::Notebooks::default() };
        nt_session::update_notebooks(path, change).unwrap_or_else(|error| {
            log::warn!("couldn't save the notebooks: {error:#}");
            nt_session::load_notebooks(path)
        })
    }

    /// This notebook's tabs, as saved.
    pub(super) fn saved_tabs(&self) -> Vec<String> {
        let Some(path) = &self.state_path else { return Vec::new() };
        nt_session::load_notebooks(path).tabs.get(self.notebook.root()).cloned().unwrap_or_default()
    }

    /// Saves the tabs, and which page is open.
    fn save_tabs(&self) {
        let (root, tabs, page) = (self.notebook.root().to_path_buf(), self.tabs.clone(), self.page.clone());
        self.update_state(|state| {
            if tabs.is_empty() {
                state.tabs.remove(&root);
            } else {
                state.tabs.insert(root.clone(), tabs);
            }
            match page {
                Some(page) => state.open.insert(root, page),
                None => state.open.remove(&root),
            };
        });
    }

    /// The page that was open last time in this notebook, if it's there.
    pub(super) fn saved_open_page(&self) -> Option<String> {
        let state = nt_session::load_notebooks(self.state_path.as_ref()?);
        let page = state.open.get(self.notebook.root())?;
        self.pages.iter().any(|entry| &entry.name == page).then(|| page.clone())
    }

    /// Page `name` was opened: it gets a tab (at the end, if it had none).
    pub(super) fn add_tab(&mut self, name: &str) {
        if !self.tabs.iter().any(|tab| tab == name) {
            self.tabs.push(name.to_string());
            if self.tabs.len() > MAX_TABS
                && let Some(index) = self.tabs.iter().position(|tab| tab != name)
            {
                self.tabs.remove(index);
            }
        }
        self.save_tabs();
    }

    /// The pages were read again: tabs of pages that are gone go.
    pub(super) fn drop_missing_tabs(&mut self) {
        if !self.notebook.root().is_dir() {
            return; // Not there (a drive not mounted?): keep them.
        }
        let before = self.tabs.len();
        let pages = &self.pages;
        self.tabs.retain(|tab| pages.iter().any(|page| &page.name == tab));
        if self.tabs.len() != before {
            self.save_tabs();
        }
    }

    /// Page `old` became `new`: so do its tabs (and its sub-pages').
    pub(super) fn rename_tabs(&mut self, old: &str, new: &str) {
        for tab in &mut self.tabs {
            if tab == old {
                *tab = new.to_string();
            } else if let Some(rest) = tab.strip_prefix(&format!("{old}:")) {
                *tab = format!("{new}:{rest}");
            }
        }
        self.save_tabs();
    }

    /// Closes the tab of `name`; if it's the open page, the tab beside it
    /// is opened (or nothing, if it was the last).
    pub fn close_tab(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.tabs.iter().position(|tab| tab == name) else { return };
        self.tabs.remove(index);
        self.save_tabs();
        if self.page.as_deref() == Some(name) {
            match self.tabs.get(index).or_else(|| self.tabs.last()).cloned() {
                Some(next) => self.open_page(&next, None, window, cx),
                None => {
                    self.save(cx);
                    self.close_page();
                    self.save_tabs();
                    self.focus_sidebar(window, cx);
                }
            }
        }
        cx.notify();
    }

    /// Ctrl+PageDown / Ctrl+PageUp: the next / previous tab.
    pub fn cycle_tab(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.is_empty() {
            return;
        }
        let count = self.tabs.len() as isize;
        let next = match self.page.as_ref().and_then(|page| self.tabs.iter().position(|tab| tab == page)) {
            Some(index) => (index as isize + delta).rem_euclid(count),
            None => 0,
        };
        let name = self.tabs[next as usize].clone();
        self.open_page(&name, None, window, cx);
    }

    pub fn tabs(&self) -> &[String] {
        &self.tabs
    }

    /// The notebooks to choose from: the shown one, the ones chosen
    /// before, and Zim's (whose folders are there).
    pub fn notebooks(&self) -> Vec<PathBuf> {
        let saved = self.state_path.as_ref().map(|path| nt_session::load_notebooks(path).known).unwrap_or_default();
        let mut all = vec![self.notebook.root().to_path_buf()];
        for root in saved.into_iter().chain(Notebook::zims().into_iter().filter(|root| root.is_dir())) {
            if !all.contains(&root) {
                all.push(root);
            }
        }
        all
    }

    /// The menu of the sidebar's title.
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
                    state.tabs.remove(&gone);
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
            self.save(cx);
            self.close_page();
            self.notebook = Notebook::new(root.clone());
            self.expanded.clear();
            self.search = crate::line_input::LineInput::default();
            self.searching = false;
            self.hits.clear();
            self.input = None;
            self.confirm_delete = None;
            self.selected = 0;
        }
        let state = self.update_state(|state| {
            state.current = Some(root.clone());
            if !state.known.contains(&root) {
                state.known.push(root.clone());
            }
        });
        self.tabs = state.tabs.get(&root).cloned().unwrap_or_default();
        self.shown(window, cx);
        if self.page.is_none() {
            self.focus_sidebar(window, cx);
        }
        cx.notify();
    }

    /// Makes a notebook in folder `root` (with Zim's `notebook.zim`; a
    /// folder that's there is left as it is) and shows it.
    pub fn make_notebook(&mut self, root: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        match Notebook::new(root.clone()).ensure() {
            Ok(()) => {
                self.switch_notebook(root.clone(), window, cx);
                cx.emit(NotesEvent::Toast(Toast::done(format!(
                    "Notebook {} is ready: press n for its first page",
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

    /// The sidebar's title: the notebook's name, a click lists them all.
    pub(super) fn render_notebook_title(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("notes-notebook")
            .flex()
            .flex_1()
            .min_w_0()
            .gap_1()
            .items_center()
            .cursor_pointer()
            .font_weight(gpui::FontWeight::BOLD)
            .text_color(chrome::bar_text())
            .child(div().min_w_0().truncate().child(self.notebook.name()))
            .child(div().text_color(chrome::hint_text()).child("▾"))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.focus_sidebar(window, cx);
                    cx.emit(NotesEvent::NotebookMenu(event.position));
                }),
            )
            .into_any_element()
    }

    /// The tabs of the pages opened, above the page.
    pub(super) fn render_tabs(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.tabs.is_empty() {
            return None;
        }
        let tabs = self.tabs.iter().enumerate().map(|(index, name)| {
            let open = self.page.as_deref() == Some(name.as_str());
            // The page's own name; the full one if another tab has it too.
            let short = name.rsplit(':').next().unwrap_or(name);
            let clash = self.tabs.iter().filter(|tab| tab.rsplit(':').next() == Some(short)).count() > 1;
            let label = if clash { name.replace(':', " › ") } else { short.to_string() };
            let (open_name, close_name, middle_name) = (name.clone(), name.clone(), name.clone());
            div()
                .id(("notes-tab", index))
                .flex()
                .flex_shrink_0()
                .items_center()
                .gap_1()
                .pl_3()
                .pr_1()
                .h_full()
                .max_w(px(220.0))
                .border_r_1()
                .border_color(chrome::divider())
                .cursor_pointer()
                .when(open, |tab| tab.bg(chrome::window_background()).text_color(syntax_theme::text()))
                .when(!open, |tab| tab.text_color(chrome::hint_text()))
                .child(div().min_w_0().truncate().child(label))
                .child(
                    div()
                        .id(("notes-tab-close", index))
                        .px_1()
                        .rounded_sm()
                        .text_color(chrome::hint_text())
                        .hover(|close| close.bg(chrome::divider()))
                        .child("×")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.close_tab(&close_name, window, cx);
                        })),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    if this.page.as_deref() == Some(open_name.as_str()) {
                        this.focus_page(window, cx);
                    } else {
                        this.open_page(&open_name, None, window, cx);
                    }
                }))
                .on_mouse_down(
                    gpui::MouseButton::Middle,
                    cx.listener(move |this, _, window, cx| this.close_tab(&middle_name, window, cx)),
                )
        });
        Some(
            div()
                .id("notes-tabs")
                .flex()
                .flex_shrink_0()
                .h(px(30.0))
                .overflow_x_scroll()
                .border_b_1()
                .border_color(chrome::divider())
                .bg(chrome::bar_background())
                .text_sm()
                .children(tabs)
                .into_any_element(),
        )
    }

    /// A notebook whose folder isn't there yet: make it, or choose another.
    pub(super) fn render_no_notebook(&self, cx: &mut Context<Self>) -> AnyElement {
        let root = self.notebook.root().to_path_buf();
        let button = |id: &'static str, label: String, primary: bool| {
            div()
                .id(id)
                .px_3()
                .py_1()
                .rounded_md()
                .border_1()
                .border_color(chrome::divider())
                .cursor_pointer()
                .when(primary, |button| button.bg(chrome::view_active()).text_color(chrome::text_on_accent()))
                .when(!primary, |button| button.text_color(chrome::bar_text()))
                .child(label)
        };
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
                    .child(button("notes-make-here", format!("Make {}", tilde(&root)), true).on_click(cx.listener({
                        let root = root.clone();
                        move |this, _, window, cx| this.make_notebook(root.clone(), window, cx)
                    })))
                    .child(
                        button("notes-make-elsewhere", "New notebook somewhere else…".into(), false)
                            .on_click(cx.listener(|this, _, window, cx| this.new_notebook(window, cx))),
                    )
                    .child(
                        button("notes-open-folder", "Open a folder…".into(), false)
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
