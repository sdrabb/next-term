//! The Notes view: a Zim notebook (see `notebook.rs`), like Zim itself.
//!
//! - Left: the page tree, and a search box over every page (`/`). Keys
//!   there: `j` / `k` move, `l` / `h` (→ / ←) unfold / fold sub-pages (as
//!   do the ▸ arrows), Enter opens the page (a search result: at its
//!   line), `n` new page (`Parent:Child` makes a sub-page), `N` new
//!   sub-page of the selected one, `D` duplicates it, `r` renames, `d`
//!   deletes (after asking), Tab goes to the page, Escape clears the
//!   search, else leaves. Right-click a page for the same commands (and
//!   copying its name or link); its right edge can be dragged wider.
//! - Right: the page, in the editor. Changes are saved by themselves a
//!   moment after you stop typing, and when you switch pages, as Zim does.
//!
//! Pictures: pasting one (a screenshot, say) saves it in the page's folder
//! and puts `{{./pasted_image.png}}` in the page, as Zim does. The page's
//! pictures are shown as a strip under it (the one on the cursor's line
//! marked); a click goes to its line, a double-click opens it.
//!
//! The tree is read again whenever the view is shown (the notebook may be
//! changed in Zim too), and a page that changed on disk is reloaded if it
//! has no unsaved changes here.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use gpui::prelude::FluentBuilder as _;
use gpui::StyledImage as _;
use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Pixels, Point, Render, ScrollStrategy,
    StatefulInteractiveElement as _, Styled as _, Subscription, UniformListScrollHandle, Window, div, px,
    uniform_list,
};
use nt_editor::{Keymap, Position};
use nt_syntax::SyntaxSet;

mod notebooks;
mod page_view;

pub use notebooks::starting_root;

use crate::actions::{Copy, Paste};
use crate::editor_view::{EditorView, EditorViewEvent};
use crate::font::FontSettings;
use crate::line_input::{LineInput, LineKey};
use crate::notebook::{Hit, Notebook, PageEntry};
use crate::toast::Toast;
use crate::{chrome, syntax_theme};

const ROW_HEIGHT: f32 = 24.0;
const SIDEBAR_WIDTH: f32 = 280.0;
const SIDEBAR_MIN_WIDTH: f32 = 140.0;
/// The height of the pictures in the strip under a page.
const IMAGE_HEIGHT: f32 = 150.0;
/// Room dragging the sidebar wider leaves for the page.
const PAGE_MIN_WIDTH: f32 = 240.0;

/// What's dragged when the sidebar's edge is dragged.
struct SidebarResize;

/// A command on a page of the tree (its right-click menu), or with no
/// page (the menu of the empty space below the pages).
#[derive(Debug, Clone, PartialEq, gpui::Action)]
#[action(namespace = notes, no_json)]
pub struct PageCommand {
    pub op: PageOp,
    pub page: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageOp {
    Open,
    /// A new page beside it (with the same parent).
    NewPage,
    NewSubPage,
    Duplicate,
    Rename,
    Delete,
    CopyName,
    /// `[[Page:Name]]`, Zim's link to it.
    CopyLink,
    OpenInZim,
}
/// Changes are saved this long after the last one.
const AUTOSAVE_DELAY: Duration = Duration::from_millis(1000);

/// What the view asks the workspace for.
#[derive(Debug, Clone)]
pub enum NotesEvent {
    Toast(Toast),
    /// Right-click in the page, at this window position.
    ContextMenu(Point<Pixels>),
    /// Right-click in the tree, on this page (or below the pages).
    TreeMenu(Point<Pixels>, Option<String>),
    /// A click on the notebook's name (the sidebar's title), here.
    NotebookMenu(Point<Pixels>),
    /// Leave the view.
    Close,
}

/// What the line being typed in the sidebar is for.
#[derive(Debug, Clone, PartialEq, Eq)]
enum InputFor {
    NewPage,
    Rename(String),
}

/// The editor's settings, from the workspace.
#[derive(Clone)]
pub struct EditorSettings {
    pub font: FontSettings,
    pub syntax: Arc<SyntaxSet>,
    pub show_whitespace: bool,
    pub keymap: Keymap,
}

pub struct NotesView {
    notebook: Notebook,
    settings: EditorSettings,
    pages: Vec<PageEntry>,
    /// The pages whose sub-pages are shown, and the indexes into `pages`
    /// of the rows the tree shows (pages whose parents are all unfolded).
    expanded: HashSet<String>,
    tree: Vec<usize>,
    /// The search typed; while it isn't empty, the list shows `hits`.
    search: LineInput,
    /// Typing goes to the search box.
    searching: bool,
    hits: Vec<Hit>,
    selected: usize,
    /// The open page, its editor, and when its file last changed.
    page: Option<String>,
    editor: Option<Entity<EditorView>>,
    page_modified: Option<SystemTime>,
    _editor_events: Option<Subscription>,
    /// Bumped on every change; an autosave for an older one does nothing.
    edits: u64,
    input: Option<(InputFor, LineInput)>,
    confirm_delete: Option<String>,
    /// The page last had the keyboard (else the sidebar).
    page_focused: bool,
    focus_handle: FocusHandle,
    /// The page shows its source in the editor (else it's shown as Zim
    /// shows it), the rendered view's keyboard focus and scrolling, and
    /// the line to scroll it to on the next frame.
    editing: bool,
    view_focus: FocusHandle,
    view_scroll: gpui::ScrollHandle,
    scroll_to_line: Option<usize>,
    scroll: UniformListScrollHandle,
    /// The sidebar's width (its edge can be dragged).
    sidebar_width: f32,
    /// The open page's pictures: (line, file), from its text.
    images: Vec<(usize, PathBuf)>,
    /// The pages opened, as tabs above the page; where the notebooks
    /// (and their tabs) are kept.
    tabs: Vec<String>,
    state_path: Option<PathBuf>,
}

impl EventEmitter<NotesEvent> for NotesView {}

impl Focusable for NotesView {
    /// The page, if it had the keyboard last, else the sidebar.
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match &self.editor {
            Some(editor) if self.page_focused && self.editing => editor.focus_handle(cx),
            Some(_) if self.page_focused => self.view_focus.clone(),
            _ => self.focus_handle.clone(),
        }
    }
}

impl NotesView {
    pub fn new(notebook: Notebook, settings: EditorSettings, cx: &mut Context<Self>) -> Self {
        let mut view = Self {
            notebook,
            settings,
            pages: Vec::new(),
            expanded: HashSet::new(),
            tree: Vec::new(),
            search: LineInput::default(),
            searching: false,
            hits: Vec::new(),
            selected: 0,
            page: None,
            editor: None,
            page_modified: None,
            _editor_events: None,
            edits: 0,
            input: None,
            confirm_delete: None,
            page_focused: false,
            focus_handle: cx.focus_handle(),
            editing: false,
            view_focus: cx.focus_handle(),
            view_scroll: gpui::ScrollHandle::new(),
            scroll_to_line: None,
            scroll: UniformListScrollHandle::new(),
            sidebar_width: SIDEBAR_WIDTH,
            images: Vec::new(),
            tabs: Vec::new(),
            state_path: nt_session::notebooks_path(),
        };
        view.tabs = view.saved_tabs();
        view
    }

    pub fn notebook(&self) -> &Notebook {
        &self.notebook
    }

    /// The pages, in tree order.
    pub fn pages(&self) -> &[PageEntry] {
        &self.pages
    }

    /// The open page's name.
    pub fn page(&self) -> Option<&str> {
        self.page.as_deref()
    }

    pub fn editor(&self) -> Option<&Entity<EditorView>> {
        self.editor.as_ref()
    }

    pub fn set_settings(&mut self, settings: EditorSettings, cx: &mut Context<Self>) {
        if let Some(editor) = &self.editor {
            editor.update(cx, |editor, cx| editor.set_keymap(settings.keymap, cx));
        }
        self.settings = settings;
    }

    /// The view is shown: read the tree again, reload the page if it
    /// changed on disk, and open one if none is (the last changed).
    pub fn shown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reload_pages();
        let changed_on_disk = self.page.as_ref().is_some_and(|page| {
            modified_time(&self.notebook.path_of(page)) != self.page_modified
        });
        let unsaved = self.editor.as_ref().is_some_and(|editor| editor.read(cx).is_modified());
        match self.page.clone() {
            // Gone (renamed or deleted elsewhere): not made again.
            Some(page) if !self.pages.iter().any(|entry| entry.name == page) && !unsaved => {
                self.close_page();
            }
            Some(page) if changed_on_disk && !unsaved => self.open_page(&page, None, window, cx),
            _ => {}
        }
        // The page open last time, else the one changed last.
        if self.page.is_none()
            && let Some(page) = self.saved_open_page().or_else(|| self.last_changed_page())
        {
            self.open_page(&page, None, window, cx);
        }
        self.select_page();
        cx.notify();
    }

    /// The view is hidden: save the page.
    pub fn hidden(&mut self, cx: &mut Context<Self>) {
        self.save(cx);
    }

    fn reload_pages(&mut self) {
        self.pages = self.notebook.pages();
        self.rebuild_tree();
        if !self.search.text().is_empty() {
            self.hits = self.notebook.search(self.search.text());
        }
        self.selected = self.selected.min(self.row_count().saturating_sub(1));
        self.drop_missing_tabs();
    }

    fn last_changed_page(&self) -> Option<String> {
        self.pages
            .iter()
            .filter_map(|page| Some((modified_time(&self.notebook.path_of(&page.name))?, &page.name)))
            .max()
            .map(|(_, name)| name.clone())
    }

    /// Adds `note` at the end of page `name` (made if it's new): in its
    /// editor if it's open (and saved), else in its file.
    pub fn append(&mut self, name: &str, note: &str, cx: &mut Context<Self>) -> anyhow::Result<String> {
        let name = crate::notebook::clean_name(name)?;
        match (&self.editor, &self.page) {
            (Some(editor), Some(page)) if *page == name => {
                editor.update(cx, |editor, cx| editor.append_and_save(note, cx))?;
                self.page_modified = modified_time(&self.notebook.path_of(&name));
            }
            _ => {
                self.notebook.append(&name, note)?;
            }
        }
        self.reload_pages();
        cx.notify();
        Ok(name)
    }

    /// Opens page `name` (made if it's new), at `line` if given, and gives
    /// it the keyboard.
    pub fn open_page(&mut self, name: &str, line: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        if self.page.as_deref() != Some(name) {
            self.save(cx);
        }
        let path = match self.notebook.create(name) {
            Ok(path) => path,
            Err(error) => return cx.emit(NotesEvent::Toast(Toast::failed(format!("{error:#}")))),
        };
        let settings = self.settings.clone();
        let title = name.to_string();
        let editor = cx.new(|cx| {
            EditorView::new(path.clone(), title, settings.font, settings.syntax, settings.show_whitespace, settings.keymap, cx)
        });
        // Below the title, or at the line asked for.
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let line = line.unwrap_or_else(|| text.lines().count().saturating_sub(1));
        editor.update(cx, |editor, cx| editor.go_to(Position::new(line, 0), cx));
        self._editor_events = Some(cx.subscribe_in(&editor, window, |this, _, event, window, cx| match event {
            EditorViewEvent::Focused => {
                this.page_focused = true;
                cx.notify();
            }
            EditorViewEvent::TitleChanged => this.autosave_later(window, cx),
            EditorViewEvent::ContextMenu(position) => cx.emit(NotesEvent::ContextMenu(*position)),
            EditorViewEvent::Notify(toast) => cx.emit(NotesEvent::Toast(toast.clone())),
            EditorViewEvent::Close => {}
            EditorViewEvent::PasteImage(image) => this.paste_image(image, window, cx),
        }));
        self.editor = Some(editor);
        self.page = Some(name.to_string());
        self.add_tab(name);
        self.scroll_to_line = Some(line);
        self.focus_page(window, cx);
        self.page_modified = modified_time(&path);
        self.images = self.images_of(name, &text);
        self.page_focused = true;
        self.reload_pages();
        // Shown in the tree (its parents unfolded), selected unless the
        // list shows search results.
        if self.search.text().is_empty() {
            self.select_page();
        } else {
            self.unfold_parents(name);
        }
        cx.notify();
    }

    fn close_page(&mut self) {
        self.editor = None;
        self.page = None;
        self._editor_events = None;
        self.page_modified = None;
        self.page_focused = false;
    }

    /// Saves the page a moment after the last change.
    fn autosave_later(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.edits += 1;
        let edits = self.edits;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(AUTOSAVE_DELAY).await;
            this.update(cx, |this, cx| {
                if this.edits == edits {
                    this.save(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Saves the page, if it has unsaved changes.
    fn save(&mut self, cx: &mut Context<Self>) {
        let (Some(editor), Some(page)) = (&self.editor, &self.page) else { return };
        if editor.read(cx).is_modified() {
            editor.update(cx, |editor, cx| editor.save_now(cx));
            self.page_modified = modified_time(&self.notebook.path_of(page));
        }
        self.refresh_images(cx);
    }

    /// The pictures page `name`'s `text` shows.
    fn images_of(&self, name: &str, text: &str) -> Vec<(usize, PathBuf)> {
        crate::notebook::images(text)
            .into_iter()
            .map(|(line, link)| (line, self.notebook.image_path(name, &link)))
            .collect()
    }

    fn refresh_images(&mut self, cx: &mut Context<Self>) {
        let (Some(editor), Some(page)) = (&self.editor, &self.page) else { return };
        let Some(text) = editor.read(cx).text() else { return };
        let images = self.images_of(page, &text);
        if images != self.images {
            self.images = images;
            cx.notify();
        }
    }

    /// A picture was pasted into the page: saved beside it, linked at the
    /// cursor (on a line of its own, as Zim puts it).
    fn paste_image(&mut self, image: &gpui::Image, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(editor), Some(page)) = (self.editor.clone(), self.page.clone()) else { return };
        match self.notebook.save_image(&page, &image.bytes, image.format.extension()) {
            Ok(link) => {
                editor.update(cx, |editor, cx| editor.insert_text(&format!("{link}\n"), cx));
                self.save(cx);
                cx.emit(NotesEvent::Toast(Toast::done(format!("Pasted the picture as {link}"))));
            }
            Err(error) => cx.emit(NotesEvent::Toast(Toast::failed(format!("Could not paste the picture: {error:#}")))),
        }
        let _ = window;
    }

    /// The strip of the page's pictures, under it.
    fn render_images(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.images.is_empty() {
            return None;
        }
        let cursor = self.editor.as_ref().map(|editor| editor.read(cx).cursor().line);
        let thumbs = self.images.iter().enumerate().map(|(index, (line, path))| {
            let (line, path) = (*line, path.clone());
            let current = cursor == Some(line);
            let name = path.file_name().map_or_else(String::new, |name| name.to_string_lossy().into_owned());
            div()
                .id(("notes-image", index))
                .flex()
                .flex_col()
                .flex_shrink_0()
                .gap_1()
                .p_1()
                .rounded_sm()
                .border_2()
                .border_color(if current { chrome::accent() } else { chrome::divider() })
                .cursor_pointer()
                .child(
                    gpui::img(path.clone())
                        .h(px(IMAGE_HEIGHT))
                        .max_w(px(IMAGE_HEIGHT * 2.0))
                        .object_fit(gpui::ObjectFit::Contain)
                        .with_fallback(|| div().text_color(chrome::error_text()).child("can't show it").into_any_element()),
                )
                .child(div().text_xs().text_color(chrome::hint_text()).truncate().max_w(px(IMAGE_HEIGHT * 2.0)).child(format!("{name} · line {}", line + 1)))
                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    if event.click_count() == 2 {
                        crate::editor_view::open_in_browser(&path.to_string_lossy());
                        return;
                    }
                    this.edit_at(Some(line), window, cx);
                }))
        });
        Some(
            div()
                .id("notes-images")
                .flex()
                .gap_2()
                .p_2()
                .flex_shrink_0()
                .border_t_1()
                .border_color(chrome::divider())
                .bg(chrome::bar_background())
                .overflow_x_scroll()
                .children(thumbs)
                .into_any_element(),
        )
    }

    // ----- The list --------------------------------------------------------

    fn showing_hits(&self) -> bool {
        !self.search.text().is_empty()
    }

    fn row_count(&self) -> usize {
        if self.showing_hits() { self.hits.len() } else { self.tree.len() }
    }

    /// The rows of the tree: pages whose parents are all unfolded.
    fn rebuild_tree(&mut self) {
        let expanded = &self.expanded;
        self.tree = (0..self.pages.len())
            .filter(|&index| {
                let name = &self.pages[index].name;
                let mut parent = name.as_str();
                while let Some((up, _)) = parent.rsplit_once(':') {
                    if !expanded.contains(up) {
                        return false;
                    }
                    parent = up;
                }
                true
            })
            .collect();
    }

    /// Whether page `index` (into `pages`) has sub-pages.
    fn has_children(&self, index: usize) -> bool {
        self.pages
            .get(index + 1)
            .is_some_and(|next| next.name.starts_with(&format!("{}:", self.pages[index].name)))
    }

    /// Unfolds (or folds) the sub-pages of tree row `row`. Folding a page
    /// with none, or folded already, goes to its parent.
    fn fold(&mut self, row: usize, unfold: bool) {
        let Some(&index) = self.tree.get(row) else { return };
        let name = self.pages[index].name.clone();
        if unfold {
            if self.has_children(index) {
                self.expanded.insert(name);
            }
        } else if self.has_children(index) && self.expanded.contains(&name) {
            self.expanded.remove(&name);
        } else if let Some((parent, _)) = name.rsplit_once(':') {
            self.expanded.remove(parent);
            self.rebuild_tree();
            return self.select_named(&parent.to_string());
        }
        self.rebuild_tree();
    }

    /// Unfolds the parents of page `name`.
    fn unfold_parents(&mut self, name: &str) {
        let mut parent = name;
        while let Some((up, _)) = parent.rsplit_once(':') {
            self.expanded.insert(up.to_string());
            parent = up;
        }
        self.rebuild_tree();
    }

    /// Selects page `name` in the tree, unfolding its parents.
    fn select_named(&mut self, name: &str) {
        self.unfold_parents(name);
        if let Some(row) = self.tree.iter().position(|&index| self.pages[index].name == name) {
            self.selected = row;
            self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        }
    }

    /// Selects the open page in the tree.
    fn select_page(&mut self) {
        if let Some(page) = self.page.clone() {
            self.select_named(&page);
        }
    }

    fn move_selection(&mut self, delta: isize) {
        let last = self.row_count() as isize - 1;
        self.selected = (self.selected as isize + delta).clamp(0, last.max(0)) as usize;
        self.scroll.scroll_to_item(self.selected, ScrollStrategy::Nearest);
    }

    /// The page of the selected row.
    fn selected_page(&self) -> Option<String> {
        if self.showing_hits() {
            self.hits.get(self.selected).map(|hit| hit.page.clone())
        } else {
            self.tree.get(self.selected).map(|&index| self.pages[index].name.clone())
        }
    }

    fn open_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (page, line) = if self.showing_hits() {
            match self.hits.get(self.selected) {
                Some(hit) => (hit.page.clone(), hit.line),
                None => return,
            }
        } else {
            match self.tree.get(self.selected).map(|&index| &self.pages[index]) {
                Some(page) => (page.name.clone(), None),
                None => return,
            }
        };
        if self.page.as_deref() == Some(page.as_str()) && line.is_none() {
            self.focus_page(window, cx);
            return cx.notify();
        }
        if let (Some(line), Some(editor)) = (line, &self.editor)
            && self.page.as_deref() == Some(page.as_str())
        {
            editor.update(cx, |editor, cx| editor.go_to(Position::new(line, 0), cx));
            self.scroll_to_line = Some(line);
            self.focus_page(window, cx);
            return cx.notify();
        }
        self.open_page(&page, line, window, cx);
    }

    fn search_changed(&mut self) {
        self.hits = self.notebook.search(self.search.text());
        self.selected = 0;
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
    }

    fn submit_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((purpose, input)) = self.input.take() else { return };
        let name = input.text().trim().to_string();
        if name.is_empty() {
            return;
        }
        match purpose {
            InputFor::NewPage => {
                if let Err(error) = crate::notebook::clean_name(&name) {
                    return cx.emit(NotesEvent::Toast(Toast::failed(format!("{error:#}"))));
                }
                self.open_page(&name, None, window, cx);
            }
            InputFor::Rename(old) => {
                self.save(cx);
                match self.notebook.rename(&old, &name) {
                    Ok(path) => {
                        let new = self.notebook.page_of(&path).unwrap_or(name);
                        // The open page, or one under it, moved.
                        let open = self.page.clone();
                        self.rename_tabs(&old, &new);
                        self.reload_pages();
                        if let Some(open) = open {
                            if open == old {
                                self.open_page(&new, None, window, cx);
                            } else if let Some(rest) = open.strip_prefix(&format!("{old}:")) {
                                self.open_page(&format!("{new}:{rest}"), None, window, cx);
                            }
                        }
                        cx.emit(NotesEvent::Toast(Toast::done(format!("Renamed {old} to {new}"))));
                    }
                    Err(error) => cx.emit(NotesEvent::Toast(Toast::failed(format!("Could not rename: {error:#}")))),
                }
            }
        }
    }

    fn delete(&mut self, name: &str, cx: &mut Context<Self>) {
        let open = self.page.clone();
        match self.notebook.delete(name) {
            Ok(deleted) => {
                if open.is_some_and(|open| open == name || open.starts_with(&format!("{name}:"))) {
                    self.close_page();
                }
                let place = match deleted {
                    nt_project::file_ops::Deleted::ToTrash => "to the trash",
                    nt_project::file_ops::Deleted::ForGood => "for good",
                };
                cx.emit(NotesEvent::Toast(Toast::done(format!("Deleted {name} ({place})"))));
            }
            Err(error) => cx.emit(NotesEvent::Toast(Toast::failed(format!("Could not delete {name}: {error:#}")))),
        }
        self.reload_pages();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        if let Some((_, input)) = &mut self.input {
            match input.key(keystroke) {
                LineKey::Ignored => return,
                LineKey::Submit => self.submit_input(window, cx),
                LineKey::Cancel => self.input = None,
                LineKey::Changed => {}
            }
            cx.stop_propagation();
            return cx.notify();
        }
        if self.searching {
            match keystroke.key.as_str() {
                "down" => self.move_selection(1),
                "up" => self.move_selection(-1),
                "tab" => self.searching = false,
                _ => match self.search.key(keystroke) {
                    LineKey::Ignored => return,
                    LineKey::Submit => {
                        self.searching = false;
                        self.open_selected(window, cx);
                    }
                    LineKey::Cancel => {
                        self.searching = false;
                        self.search = LineInput::default();
                        self.hits.clear();
                        self.select_page();
                    }
                    LineKey::Changed => self.search_changed(),
                },
            }
            cx.stop_propagation();
            return cx.notify();
        }
        let modifiers = keystroke.modifiers;
        if modifiers.control || modifiers.platform || modifiers.alt {
            return;
        }
        let key = if keystroke.key.chars().count() > 1 {
            keystroke.key.as_str()
        } else {
            keystroke.key_char.as_deref().unwrap_or(keystroke.key.as_str())
        };
        cx.stop_propagation();
        if let Some(name) = self.confirm_delete.take() {
            if matches!(key, "y" | "enter") {
                self.delete(&name, cx);
            }
            return cx.notify();
        }
        match key {
            "j" | "down" => self.move_selection(1),
            "k" | "up" => self.move_selection(-1),
            "l" | "right" if !self.showing_hits() => self.fold(self.selected, true),
            "h" | "left" if !self.showing_hits() => self.fold(self.selected, false),
            "enter" | "o" => return self.open_selected(window, cx),
            "/" | "f" => self.start_search(cx),
            "n" => self.input = Some((InputFor::NewPage, LineInput::default())),
            "N" => {
                let page = self.selected_page();
                self.run(PageOp::NewSubPage, page, window, cx);
            }
            "D" => {
                let page = self.selected_page();
                self.run(PageOp::Duplicate, page, window, cx);
            }
            "r" => {
                if let Some(page) = self.selected_page() {
                    self.input = Some((InputFor::Rename(page.clone()), LineInput::new(page)));
                }
            }
            "d" => self.confirm_delete = self.selected_page(),
            "tab" => self.focus_page(window, cx),
            "escape" if self.showing_hits() => {
                self.search = LineInput::default();
                self.hits.clear();
                self.select_page();
            }
            "escape" | "q" => cx.emit(NotesEvent::Close),
            _ => {}
        }
        cx.notify();
    }

    fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        let pasted = match &mut self.input {
            Some((_, input)) => input.paste(cx),
            None if self.searching => self.search.paste(cx),
            None => false,
        };
        if pasted && self.input.is_none() {
            self.search_changed();
        }
        cx.notify();
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, input)) = &self.input {
            input.copy(cx);
        }
    }

    /// `SPC /`, `SPC s p` in the notebook: type in the search box.
    pub fn search_pages(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_sidebar(window, cx);
        self.input = None;
        self.start_search(cx);
    }

    /// Typing goes to the search box. The page is saved first: the search
    /// reads the files.
    fn start_search(&mut self, cx: &mut Context<Self>) {
        self.save(cx);
        self.searching = true;
        cx.notify();
    }

    /// The file of the open page.
    pub fn page_path(&self) -> Option<PathBuf> {
        self.page.as_ref().map(|page| self.notebook.path_of(page))
    }

    /// The entries of the tree's right-click menu, for `page` (or below
    /// the pages).
    pub fn tree_menu(&self, page: Option<&str>) -> Vec<crate::context_menu::MenuEntry> {
        use crate::context_menu::MenuEntry;
        let command = |op: PageOp| PageCommand { op, page: page.map(str::to_string) };
        let Some(_) = page else {
            return vec![MenuEntry::item("New page…", "n", command(PageOp::NewPage))];
        };
        let mut entries = vec![
            MenuEntry::item("Open", "Enter", command(PageOp::Open)),
            MenuEntry::Separator,
            MenuEntry::item("New page here…", "n", command(PageOp::NewPage)),
            MenuEntry::item("New sub-page…", "N", command(PageOp::NewSubPage)),
            MenuEntry::item("Duplicate", "D", command(PageOp::Duplicate)),
            MenuEntry::item("Rename…", "r", command(PageOp::Rename)),
            MenuEntry::item("Delete…", "d", command(PageOp::Delete)),
            MenuEntry::Separator,
            MenuEntry::item("Copy page name", "", command(PageOp::CopyName)),
            MenuEntry::item("Copy link [[…]]", "", command(PageOp::CopyLink)),
        ];
        if zim_installed() {
            entries.push(MenuEntry::Separator);
            entries.push(MenuEntry::item("Open in Zim", "", command(PageOp::OpenInZim)));
        }
        entries
    }

    /// A command from the tree's menu.
    fn page_command(&mut self, command: &PageCommand, window: &mut Window, cx: &mut Context<Self>) {
        self.run(command.op.clone(), command.page.clone(), window, cx);
    }

    fn run(&mut self, op: PageOp, page: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        // Back to the sidebar (the page's commands may type there).
        if !matches!(op, PageOp::Open) {
            self.focus_sidebar(window, cx);
        }
        match (op, page) {
            (PageOp::NewPage, page) => {
                // Beside it: with the same parent.
                let prefix = page
                    .as_deref()
                    .and_then(|page| page.rsplit_once(':'))
                    .map_or_else(String::new, |(parent, _)| format!("{parent}:"));
                self.input = Some((InputFor::NewPage, LineInput::new(prefix)));
            }
            (_, None) => {}
            (PageOp::Open, Some(page)) => self.open_page(&page, None, window, cx),
            (PageOp::NewSubPage, Some(page)) => {
                self.input = Some((InputFor::NewPage, LineInput::new(format!("{page}:"))));
            }
            (PageOp::Duplicate, Some(page)) => {
                self.save(cx);
                match self.notebook.duplicate(&page) {
                    Ok(copy) => {
                        self.open_page(&copy, None, window, cx);
                        self.focus_sidebar(window, cx);
                        cx.emit(NotesEvent::Toast(Toast::done(format!("Made {copy}"))));
                    }
                    Err(error) => cx.emit(NotesEvent::Toast(Toast::failed(format!("Could not duplicate {page}: {error:#}")))),
                }
            }
            (PageOp::Rename, Some(page)) => self.input = Some((InputFor::Rename(page.clone()), LineInput::new(page))),
            (PageOp::Delete, Some(page)) => self.confirm_delete = Some(page),
            (PageOp::CopyName, Some(page)) => {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(page.clone()));
                cx.emit(NotesEvent::Toast(Toast::done(format!("Copied {page}"))));
            }
            (PageOp::CopyLink, Some(page)) => {
                let link = format!("[[{page}]]");
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(link.clone()));
                cx.emit(NotesEvent::Toast(Toast::done(format!("Copied {link}"))));
            }
            (PageOp::OpenInZim, Some(page)) => self.open_in_zim(Some(&page), cx),
        }
        cx.notify();
    }

    /// Opens the notebook in Zim, at `page`.
    pub fn open_in_zim(&mut self, page: Option<&str>, cx: &mut Context<Self>) {
        let mut command = std::process::Command::new("zim");
        command.arg(self.notebook.root());
        if let Some(page) = page {
            command.arg(page);
        }
        let spawned = command
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
        match spawned {
            Ok(mut child) => drop(std::thread::spawn(move || child.wait())),
            Err(error) => cx.emit(NotesEvent::Toast(Toast::failed(format!("Could not start Zim: {error}")))),
        }
    }

    /// The sidebar took a click: it has the keyboard now.
    fn focus_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        self.page_focused = false;
    }

    // ----- Rendering -----------------------------------------------------------

    fn render_rows(&mut self, range: std::ops::Range<usize>, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let focused = self.focus_handle.is_focused(window);
        range
            .filter(|index| *index < self.row_count())
            .map(|index| {
                let selected = index == self.selected;
                let row = div()
                    .id(("notes-row", index))
                    .flex()
                    .items_center()
                    .gap_2()
                    .h(px(ROW_HEIGHT))
                    .px_3()
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .when(selected, |row| {
                        row.bg(if focused { syntax_theme::selection() } else { syntax_theme::current_line() })
                    })
                    .on_mouse_down(
                        gpui::MouseButton::Right,
                        cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            this.focus_sidebar(window, cx);
                            this.selected = index;
                            this.searching = false;
                            let page = this.selected_page();
                            cx.emit(NotesEvent::TreeMenu(event.position, page));
                            cx.notify();
                        }),
                    )
                    .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        this.selected = index;
                        this.searching = false;
                        if event.click_count() == 1 {
                            this.open_selected(window, cx);
                        }
                        cx.notify();
                    }));
                if self.showing_hits() {
                    let hit = &self.hits[index];
                    let (page, text) = match hit.line {
                        None => (hit.page.clone(), String::new()),
                        Some(line) => (format!("{}:{}", hit.page, line + 1), hit.text.clone()),
                    };
                    row.child(div().flex_shrink_0().text_color(syntax_theme::color(nt_syntax::HighlightKind::Heading)).child(page))
                        .child(div().flex_1().min_w_0().truncate().text_color(syntax_theme::text()).child(text))
                        .into_any_element()
                } else {
                    let page_index = self.tree[index];
                    let page = &self.pages[page_index];
                    let open = self.page.as_deref() == Some(page.name.as_str());
                    let arrow = if !self.has_children(page_index) {
                        "•"
                    } else if self.expanded.contains(&page.name) {
                        "▾"
                    } else {
                        "▸"
                    };
                    let folds = self.has_children(page_index);
                    row.child(div().w(px(14.0 * page.depth as f32)).flex_shrink_0())
                        .child(
                            div()
                                .id(("notes-fold", index))
                                .w(px(12.0))
                                .flex_shrink_0()
                                .text_color(chrome::hint_text())
                                .child(arrow)
                                .when(folds, |arrow| {
                                    arrow.on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        let unfold = !this.expanded.contains(&this.pages[this.tree[index]].name);
                                        this.fold(index, unfold);
                                        cx.notify();
                                    }))
                                }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(syntax_theme::text())
                                .when(open, |text| text.font_weight(FontWeight::BOLD))
                                .child(page.title().to_string()),
                        )
                        .into_any_element()
                }
            })
            .collect()
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> AnyElement {
        let search_line = if self.searching || !self.search.text().is_empty() {
            self.search.render(syntax_theme::text()).into_any_element()
        } else {
            div().text_color(chrome::hint_text()).child("Search all pages (/)").into_any_element()
        };
        let status: Option<AnyElement> = if let Some((purpose, input)) = &self.input {
            let label = match purpose {
                InputFor::NewPage => "New page (Parent:Child for a sub-page):".to_string(),
                InputFor::Rename(old) => format!("Rename {old} to:"),
            };
            Some(
                div()
                    .flex()
                    .flex_col()
                    .px_3()
                    .py_1()
                    .border_b_1()
                    .border_color(chrome::divider())
                    .child(div().text_color(chrome::view_active()).child(label))
                    .child(input.render(syntax_theme::text()))
                    .into_any_element(),
            )
        } else {
            self.confirm_delete.as_ref().map(|name| {
                let subs = self.notebook.sub_pages(name);
                let and = match subs {
                    0 => String::new(),
                    1 => " and its sub-page".to_string(),
                    n => format!(" and its {n} sub-pages"),
                };
                div()
                    .px_3()
                    .py_1()
                    .border_b_1()
                    .border_color(chrome::divider())
                    .text_color(chrome::error_text())
                    .child(format!("Delete {name}{and}? y / n"))
                    .into_any_element()
            })
        };
        let empty = (self.row_count() == 0).then(|| {
            let text = if self.showing_hits() {
                "Nothing found.".to_string()
            } else {
                "No pages yet. Press n (or + Page) to make one.".to_string()
            };
            div().p_3().text_color(chrome::hint_text()).child(text)
        });
        div()
            .id("notes-sidebar")
            .key_context(crate::line_input::key_context(
                if self.input.is_some() || self.searching { Some("NotesInput") } else { None },
                "NotesList",
            ))
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::copy))
            .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, window, cx| this.focus_sidebar(window, cx)))
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                    this.focus_sidebar(window, cx);
                    cx.emit(NotesEvent::TreeMenu(event.position, None));
                }),
            )
            .flex()
            .flex_col()
            .w(px(self.sidebar_width))
            .flex_shrink_0()
            .h_full()
            .border_r_1()
            .border_color(chrome::divider())
            .bg(chrome::bar_background())
            .text_sm()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .h(px(32.0))
                    .border_b_1()
                    .border_color(chrome::divider())
                    .child(self.render_notebook_title(cx))
                    .child(
                        div()
                            .id("notes-new-page")
                            .px_2()
                            .rounded_sm()
                            .border_1()
                            .border_color(chrome::divider())
                            .cursor_pointer()
                            .text_color(chrome::bar_text())
                            .child("+ Page")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.focus_sidebar(window, cx);
                                this.input = Some((InputFor::NewPage, LineInput::default()));
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .id("notes-search")
                    .px_3()
                    .py_1()
                    .border_b_1()
                    .border_color(chrome::divider())
                    .cursor_text()
                    .child(search_line)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.focus_sidebar(window, cx);
                        this.start_search(cx);
                    })),
            )
            .children(status)
            .children(empty)
            .child(
                uniform_list("notes-rows", self.row_count(), cx.processor(Self::render_rows))
                    .track_scroll(&self.scroll)
                    .flex_1(),
            )
            .child(
                div()
                    .px_3()
                    .py_1()
                    .border_t_1()
                    .border_color(chrome::divider())
                    .text_xs()
                    .text_color(chrome::hint_text())
                    .child("n new · r rename · d delete · / search · Ctrl+P go to · h/l fold · Tab page"),
            )
            .into_any_element()
    }
}

impl Render for NotesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page: AnyElement = match &self.editor {
            Some(editor) => {
                let body = if self.editing {
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .child(div().flex_1().min_h_0().child(editor.clone()))
                        .children(self.render_images(cx))
                        .into_any_element()
                } else {
                    self.render_view(window, cx)
                };
                div()
                    .key_context("NotesPage")
                    .on_action(cx.listener(Self::toggle_edit))
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .children(self.render_tabs(cx))
                    .child(self.render_page_bar(cx))
                    .child(body)
                    .into_any_element()
            }
            None if !self.notebook.root().is_dir() => self.render_no_notebook(cx),
            None => div()
                .flex_1()
                .p_4()
                .text_color(chrome::hint_text())
                .child(format!(
                    "Your notebook is {} (Zim can open it too). Make a page with n or + Page, or select text in a terminal or a file, right-click, Add to notes.",
                    self.notebook.root().display()
                ))
                .into_any_element(),
        };
        div()
            .key_context("Notes")
            // The tree's menu commands, wherever the keyboard is.
            .on_action(cx.listener(Self::page_command))
            .on_action(cx.listener(Self::notebook_command))
            .flex()
            .size_full()
            .bg(chrome::window_background())
            .child(self.render_sidebar(cx))
            .child(self.render_resize_handle(cx))
            .child(page)
    }
}

impl NotesView {
    pub fn set_sidebar_width(&mut self, width: f32) {
        self.sidebar_width = width.max(SIDEBAR_MIN_WIDTH);
    }

    /// The sidebar's width, if it isn't the default (for the session).
    pub fn custom_sidebar_width(&self) -> Option<f32> {
        (self.sidebar_width != SIDEBAR_WIDTH).then_some(self.sidebar_width)
    }

    /// The strip at the sidebar's right edge: drag it to make the sidebar
    /// narrower or wider; double-click it for the default width.
    fn render_resize_handle(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("notes-sidebar-resize")
            .w(px(5.0))
            .ml(px(-3.0))
            .mr(px(-2.0))
            .h_full()
            .flex_shrink_0()
            .cursor_col_resize()
            .on_drag(SidebarResize, |_, _, _, cx| {
                cx.stop_propagation();
                cx.new(|_| gpui::Empty)
            })
            .on_drag_move(cx.listener(|this, event: &gpui::DragMoveEvent<SidebarResize>, window, cx| {
                // From the view's left edge (the window's: the view fills it).
                let left = f32::from(event.bounds.left()) + 3.0 - this.sidebar_width;
                let max = (f32::from(window.viewport_size().width) - left - PAGE_MIN_WIDTH).max(SIDEBAR_MIN_WIDTH);
                let width = (f32::from(event.event.position.x) - left).clamp(SIDEBAR_MIN_WIDTH, max);
                if width != this.sidebar_width {
                    this.sidebar_width = width;
                    cx.notify();
                }
            }))
            .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                if event.click_count() == 2 {
                    this.sidebar_width = SIDEBAR_WIDTH;
                    cx.notify();
                }
            }))
            .into_any_element()
    }
}

/// Whether Zim is installed (on the `PATH`).
pub fn zim_installed() -> bool {
    std::env::var_os("PATH").is_some_and(|paths| std::env::split_paths(&paths).any(|folder| folder.join("zim").is_file()))
}

/// When the file at `path` last changed.
fn modified_time(path: &std::path::Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|metadata| metadata.modified()).ok()
}

/// The notebook folder from the settings (`notebook = "~/Notebooks/Work"`),
/// else the one Zim opens (see [`Notebook::default_root`]).
pub fn notebook_root(setting: Option<&str>) -> PathBuf {
    match setting.map(str::trim).filter(|setting| !setting.is_empty()) {
        Some(path) => match path.strip_prefix("~/") {
            Some(rest) => dirs::home_dir().unwrap_or_default().join(rest),
            None => PathBuf::from(path),
        },
        None => Notebook::default_root(),
    }
}
