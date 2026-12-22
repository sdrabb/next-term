//! The Notes view: a Zim notebook (see `notebook.rs`), with one box to find
//! or write a note, the notes, and the one open.
//!
//! - **The box** (Ctrl+P) finds a note by its name or its text as you type:
//!   ↑ / ↓ show each, Enter goes into it, Escape goes back to the one
//!   there was. If there's none, Enter writes a new one with that title
//!   (Shift+Enter always does; `Folder:Title` puts it under another page).
//! - **The list** is of the recent notes (the pinned ones, then the last
//!   changed first) or of the folders (`notes_view/folders.rs`); Ctrl+E, or
//!   the switch above it, goes from one to the other.
//! - **The page** is always ready to type in, and saved by itself
//!   (`notes_view/page.rs`; its text is `page_editor.rs`). Ctrl+N starts a
//!   new one: its first line is its title, and its name.
//! - ⋯, or a right-click in the list: pin, rename or move, duplicate,
//!   export, delete, and so on.
//!
//! While the view is shown the notebook is read again every moment: it may
//! be changed in Zim too.

use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, ClickEvent, Context, EventEmitter, FocusHandle, Focusable, FontWeight, HighlightStyle, Hsla,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, ParentElement as _, Pixels, Point, Render,
    ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, StyledText, Task, Window, div, point, px,
};

mod folders;
mod notebooks;
mod old_tasks;
mod page;
mod page_editor;
mod page_text;

pub use notebooks::starting_root;
pub use page_text::TODO;

use crate::actions::{Copy, ExportNotes, NewNote, Paste, ToggleNotesFolders};
use crate::chrome;
use crate::context_menu::MenuEntry;
use crate::icons::Icon;
use crate::line_input::{LineInput, LineKey};
use crate::notebook::{self, Found, Note, Notebook, leaf, parent};
use crate::resize::Resize;
use crate::scrollbar;
use crate::toast::Toast;
use crate::zim_markup::find_word;
use page::OpenPage;

const SIDEBAR_WIDTH: f32 = 320.0;
const SIDEBAR_MIN_WIDTH: f32 = 180.0;
/// Room dragging the sidebar wider leaves for the page.
const PAGE_MIN_WIDTH: f32 = 240.0;
/// The views' buttons at the left of the window.
const VIEW_BAR_WIDTH: f32 = 56.0;

/// The heights of the list's rows.
const GROUP_HEIGHT: f32 = 32.0;
const NOTE_HEIGHT: f32 = 54.0;
const NEW_HEIGHT: f32 = 46.0;
const FOLDER_ROW_HEIGHT: f32 = 32.0;

/// How often the notebook is read again while it's shown.
const READ_AGAIN: Duration = Duration::from_secs(2);

/// What's dragged when the sidebar's edge is dragged.
struct SidebarResize;

/// A command on a page or a folder (their menus).
#[derive(Debug, Clone, PartialEq, gpui::Action)]
#[action(namespace = notes, no_json)]
pub struct PageCommand {
    pub op: PageOp,
    pub page: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageOp {
    Open,
    /// A new note under it.
    NewIn,
    /// Shows it in the folders.
    Show,
    /// Pins it to the top of the list, or not any more.
    Pin,
    /// Every page as wide as the window, or a narrow column.
    Width,
    Rename,
    Duplicate,
    /// `[[Page:Name]]`, Zim's link to it.
    CopyLink,
    /// Its file, in Code.
    OpenSource,
    OpenInZim,
    Delete,
}

/// What the view asks the workspace for.
#[derive(Debug, Clone)]
pub enum NotesEvent {
    Toast(Toast),
    /// Right-click in the page, at this window position.
    ContextMenu(Point<Pixels>),
    /// ⋯, or a right-click in the list: this page's (or folder's)
    /// commands, here.
    PageMenu(Point<Pixels>, String),
    /// A click on a folder above the note: what's in it, here.
    FolderMenu(Point<Pixels>, String),
    /// A click on the notebook's name, here.
    NotebookMenu(Point<Pixels>),
    /// Open a file in Code, at this line (from 0).
    OpenFile(PathBuf, usize),
    /// Leave the view.
    Close,
}

/// A row of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Row {
    Group(&'static str),
    /// A note (its place in `notes`), and the line that was found.
    Note(usize, Option<String>),
    /// Make a note with this title.
    New(String),
    /// A folder; `note`: it's a note too.
    Folder { name: String, depth: usize, count: usize, note: Option<usize>, open: bool },
    /// A note in the folders, and how deep.
    Leaf(usize, usize),
    /// The new note being written, in its folder.
    Draft(usize),
}

impl Row {
    fn height(&self) -> f32 {
        match self {
            Row::Group(_) => GROUP_HEIGHT,
            Row::Note(..) => NOTE_HEIGHT,
            Row::New(_) => NEW_HEIGHT,
            Row::Folder { .. } | Row::Leaf(..) | Row::Draft(_) => FOLDER_ROW_HEIGHT,
        }
    }
}

pub struct NotesView {
    notebook: Notebook,
    /// The notes, the last changed first.
    notes: Vec<Note>,
    pinned: Vec<String>,
    rows: Vec<Row>,
    /// What's typed in the box.
    query: LineInput,
    /// While finding: the note that was open before.
    before_search: Option<Option<String>>,
    /// The row that makes a new note is the one chosen.
    on_new: bool,
    /// The list is of the folders, not of the recent notes; which are
    /// unfolded; and the one chosen, if it isn't a note.
    folders: bool,
    unfolded: HashSet<String>,
    on_folder: Option<String>,
    open: Option<OpenPage>,
    /// Bumped on every change; an autosave for an older one does nothing.
    edits: u64,
    /// Bumped when the notes are read; what an older reading found is old.
    readings: u64,
    /// The new name being typed, of this page.
    input: Option<(String, LineInput)>,
    confirm_delete: Option<String>,
    /// The page last had the keyboard (else the box).
    page_focused: bool,
    focus_handle: FocusHandle,
    scroll: ScrollHandle,
    /// The page is a narrow column, not as wide as the window.
    narrow: bool,
    /// Where the list's scrollbar was grabbed.
    scroll_grab: scrollbar::Grab,
    sidebar_width: f32,
    /// The font of code, and of the rest.
    mono: SharedString,
    family: Option<SharedString>,
    /// Where the notebooks' pinned and open pages are kept.
    state_path: Option<PathBuf>,
    visible: bool,
    _reading: Task<()>,
}

impl EventEmitter<NotesEvent> for NotesView {}

impl Focusable for NotesView {
    /// The page, if it had the keyboard last, else the box.
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match &self.open {
            Some(open) if self.page_focused => open.editor.focus_handle(cx),
            _ => self.focus_handle.clone(),
        }
    }
}

impl NotesView {
    pub fn new(notebook: Notebook, mono: SharedString, cx: &mut Context<Self>) -> Self {
        let mut view = Self {
            notebook,
            notes: Vec::new(),
            pinned: Vec::new(),
            rows: Vec::new(),
            query: LineInput::default(),
            before_search: None,
            on_new: false,
            folders: true,
            unfolded: HashSet::new(),
            on_folder: None,
            open: None,
            edits: 0,
            readings: 0,
            input: None,
            confirm_delete: None,
            page_focused: false,
            focus_handle: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            narrow: false,
            scroll_grab: Default::default(),
            sidebar_width: SIDEBAR_WIDTH,
            mono,
            family: crate::font::interface_family(cx),
            state_path: nt_session::notebooks_path(),
            visible: false,
            _reading: Self::read_again(cx),
        };
        view.pinned = view.saved_pins();
        (view.unfolded, view.folders) = view.saved_folders();
        view.narrow = view.saved_state().narrow_page;
        view
    }

    pub fn notebook(&self) -> &Notebook {
        &self.notebook
    }

    pub fn notes(&self) -> &[Note] {
        &self.notes
    }

    pub fn set_mono(&mut self, mono: SharedString, cx: &mut Context<Self>) {
        if let Some(open) = &self.open {
            open.editor.update(cx, |editor, cx| editor.set_mono(mono.clone(), cx));
        }
        self.mono = mono;
    }

    /// The view is shown: reads the notebook, and opens the page open last
    /// time (else the last changed) if none is.
    pub fn shown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.visible = true;
        self.copy_old_tasks(cx);
        self.refresh(cx);
        self.follow_disk(cx);
        if self.open.is_none() {
            let there = |name: &String| self.notes.iter().any(|note| note.name == *name);
            let page = self.saved_open_page().filter(there).or_else(|| Some(self.notes.first()?.name.clone()));
            if let Some(page) = page {
                self.open_page(&page, Vec::new(), false, window, cx);
            }
        }
        cx.notify();
    }

    /// The view is hidden: the page is saved. A new note with nothing in
    /// it goes.
    pub fn hidden(&mut self, cx: &mut Context<Self>) {
        self.visible = false;
        self.finish_page(cx);
        if self.open.as_ref().is_some_and(|open| open.name.is_none()) {
            self.open = None;
            self.page_focused = false;
        }
    }

    /// Reads the notebook again. (Only what changed is read.)
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.notes = self.notebook.notes(&self.notes);
        self.readings += 1;
        self.make_rows();
        cx.notify();
    }

    /// Reads it again every moment, in the background, while it's shown.
    fn read_again(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(READ_AGAIN).await;
                let Ok(state) = this.update(cx, |this, _| {
                    this.visible.then(|| (this.notebook.clone(), this.notes.clone(), this.readings))
                }) else {
                    break; // The view is gone.
                };
                let Some((notebook, known, reading)) = state else { continue };
                let notes = cx.background_executor().spawn(async move { notebook.notes(&known) }).await;
                let _ = this.update(cx, |this, cx| {
                    // Unless it was read, or changed here, meanwhile.
                    if this.readings == reading && this.notes != notes {
                        this.notes = notes;
                        this.make_rows();
                        this.follow_disk(cx);
                        cx.notify();
                    }
                });
            }
        })
    }

    // ----- Finding ------------------------------------------------------------------------------

    fn words(&self) -> Vec<String> {
        self.query.text().split_whitespace().map(str::to_string).collect()
    }

    fn make_rows(&mut self) {
        self.rows = if self.query.text().trim().is_empty() && self.folders {
            let draft = self.open.as_ref().filter(|open| open.name.is_none()).map(|open| open.under.as_deref());
            folders::tree(&self.notes, &self.pinned, &self.unfolded, draft)
        } else if self.query.text().trim().is_empty() {
            grouped(&self.notes, &self.pinned, &jiff::Zoned::now())
        } else {
            let found = notebook::find(&self.notes, self.query.text());
            let title = self.query.text().trim().to_string();
            let exact = self.notes.iter().any(|note| note.name.eq_ignore_ascii_case(&title));
            let rows = found.into_iter().map(|Found { index, line }| Row::Note(index, Some(line)));
            rows.chain((!exact).then_some(Row::New(title))).collect()
        };
        self.on_new &= matches!(self.rows.last(), Some(Row::New(_)));
    }

    /// The keyboard goes to the box.
    pub(super) fn focus_box(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        self.page_focused = false;
        cx.notify();
    }

    /// Ctrl+P: finds a note, from an empty box.
    pub fn find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.input = None;
        self.confirm_delete = None;
        if self.page_focused {
            self.clear_search();
        }
        self.focus_box(window, cx);
    }

    fn clear_search(&mut self) {
        self.query = LineInput::default();
        self.before_search = None;
        self.on_new = false;
        self.make_rows();
        self.scroll.set_offset(point(px(0.0), px(0.0)));
    }

    /// Remembers which note is open, when finding starts.
    fn start_search(&mut self) {
        if self.before_search.is_none() {
            self.before_search = Some(self.page().map(str::to_string));
        }
    }

    /// The box changed: shows the first note found.
    fn query_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.query.text().trim().is_empty() {
            return self.end_search(window, cx);
        }
        self.start_search();
        self.finish_page(cx);
        self.on_new = false;
        self.make_rows();
        self.scroll.set_offset(point(px(0.0), px(0.0)));
        self.choose(0, window, cx);
    }

    /// Escape: back to the list, and the note open before.
    fn end_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.before_search.take().flatten();
        self.clear_search();
        if let Some(name) = before.filter(|name| self.notes.iter().any(|note| note.name == *name)) {
            self.open_page(&name, Vec::new(), false, window, cx);
        } else if let Some(open) = &self.open {
            open.editor.update(cx, |editor, cx| editor.mark(Vec::new(), cx));
        }
        self.scroll_to_open();
    }

    /// The note or folder of a row.
    fn row_name<'a>(&'a self, row: &'a Row) -> Option<&'a str> {
        match row {
            Row::Folder { name, .. } => Some(name),
            Row::Note(note, _) | Row::Leaf(note, _) => Some(&self.notes[*note].name),
            Row::Group(_) | Row::New(_) | Row::Draft(_) => None,
        }
    }

    /// Which row is chosen: the open note's, a folder's, or the one for a
    /// new note.
    fn chosen(&self) -> Option<usize> {
        if self.on_new {
            return self.rows.len().checked_sub(1);
        }
        if self.on_folder.is_none() && self.open.as_ref().is_some_and(|open| open.name.is_none()) {
            return self.rows.iter().position(|row| matches!(row, Row::Draft(_)));
        }
        let name = self.on_folder.as_deref().or(self.page())?;
        self.rows.iter().position(|row| self.row_name(row) == Some(name))
    }

    /// Chooses row `index`: shows its note.
    fn choose(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        match self.rows.get(index) {
            Some(Row::Note(note, _) | Row::Leaf(note, _) | Row::Folder { note: Some(note), .. }) => {
                self.on_new = false;
                let name = self.notes[*note].name.clone();
                self.open_page(&name, self.words(), false, window, cx);
                self.scroll_to_open();
            }
            Some(Row::New(_)) => {
                self.on_new = true;
                self.scroll_to(index);
            }
            Some(Row::Folder { name, .. }) => {
                self.on_folder = Some(name.clone());
                self.scroll_to(index);
            }
            _ => {}
        }
        cx.notify();
    }

    /// The next (or previous) note, or row for a new one; `folders`: those
    /// too, if they aren't notes.
    fn step(&mut self, delta: isize, folders: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.start_search();
        let mut index = self.chosen().map_or(if delta > 0 { -1 } else { self.rows.len() as isize }, |index| index as isize);
        loop {
            index += delta;
            match usize::try_from(index).ok().and_then(|index| self.rows.get(index)) {
                None => return,
                Some(Row::Group(_) | Row::Draft(_)) => {}
                Some(Row::Folder { note: None, .. }) if !folders => {}
                Some(_) => return self.choose(index as usize, window, cx),
            }
        }
    }

    /// Ctrl+PageDown / Ctrl+PageUp: the next / previous note.
    pub fn next_note(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let focused = self.page_focused;
        self.step(delta, false, window, cx);
        if focused {
            self.focus_page(window, cx);
        }
    }

    fn scroll_to_open(&self) {
        if let Some(index) = self.chosen() {
            self.scroll_to(index);
        }
    }

    fn scroll_to(&self, index: usize) {
        let top: f32 = self.rows[..index].iter().map(Row::height).sum();
        // With the group's name above it.
        let above = if index == 1 { GROUP_HEIGHT } else { 0.0 };
        let height = f32::from(self.scroll.bounds().size.height);
        let offset = -f32::from(self.scroll.offset().y);
        let lowest = top + self.rows[index].height() - height;
        let new = if height <= 0.0 { offset } else { offset.min(top - above).max(lowest) };
        self.scroll.set_offset(point(px(0.0), px(-new.max(0.0))));
    }

    // ----- The keys of the box ---------------------------------------------------------------------

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        if let Some((_, input)) = &mut self.input {
            match input.key(keystroke) {
                LineKey::Ignored => return,
                LineKey::Submit => self.submit_name(cx),
                LineKey::Cancel => self.input = None,
                LineKey::Changed => {}
            }
            cx.stop_propagation();
            return cx.notify();
        }
        if self.confirm_delete.is_some() {
            match keystroke.key.as_str() {
                "enter" => self.delete(window, cx),
                "escape" => self.confirm_delete = None,
                _ => return,
            }
            cx.stop_propagation();
            return cx.notify();
        }
        match keystroke.key.as_str() {
            "down" => self.step(1, true, window, cx),
            "up" => self.step(-1, true, window, cx),
            "right" if self.fold_key(true, window, cx) => {}
            "left" if self.fold_key(false, window, cx) => {}
            "tab" => self.focus_page(window, cx),
            "enter" if keystroke.modifiers.shift => self.write_new(window, cx),
            _ => match self.query.key(keystroke) {
                LineKey::Ignored => return,
                LineKey::Submit if self.on_new => self.write_new(window, cx),
                LineKey::Submit if self.on_folder.is_some() => {
                    let folder = self.on_folder.clone().unwrap_or_default();
                    let open = self.unfolded.contains(&folder);
                    self.fold(&folder, !open, cx);
                }
                LineKey::Submit => self.focus_page(window, cx),
                LineKey::Cancel if self.before_search.is_some() || !self.query.text().is_empty() => self.end_search(window, cx),
                LineKey::Cancel => cx.emit(NotesEvent::Close),
                LineKey::Changed => self.query_changed(window, cx),
            },
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Ctrl+N: a new note, in the folder you're in if folders are shown.
    fn new_here(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let folder = self.current_folder();
        if self.notebook.root().is_dir() {
            self.start_note(folder, "", window, cx);
        }
    }

    /// A new note, with what's in the box as its title.
    fn write_new(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = self.query.text().to_string();
        self.new_note(&title, window, cx);
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        match &mut self.input {
            Some((_, input)) => _ = input.paste(cx),
            None => {
                if self.query.paste(cx) {
                    self.query_changed(window, cx);
                }
            }
        }
        cx.notify();
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        match &self.input {
            Some((_, input)) => input.copy(cx),
            None => self.query.copy(cx),
        }
    }

    // ----- The open page's commands ------------------------------------------------------------------

    /// The entries of the menu of `page`: a note, or a folder.
    pub fn page_menu(&self, page: &str) -> Vec<MenuEntry> {
        let command = |op: PageOp| PageCommand { op, page: page.to_string() };
        let new = MenuEntry::item("New note under it", "", command(PageOp::NewIn));
        let rename = MenuEntry::item("Rename or move…", "", command(PageOp::Rename));
        // Only a folder: it has no page to open or export.
        if self.page() != Some(page) {
            return vec![
                MenuEntry::item(format!("New note in {}", leaf(page)), "", command(PageOp::NewIn)),
                rename,
                MenuEntry::Separator,
                MenuEntry::item("Delete…", "", command(PageOp::Delete)),
            ];
        }
        let pin = if self.pinned.iter().any(|pin| pin == page) { "Unpin" } else { "Pin to the top" };
        let mut entries = vec![
            MenuEntry::item(pin, "", command(PageOp::Pin)),
            rename,
            MenuEntry::item("Duplicate", "", command(PageOp::Duplicate)),
            new,
            MenuEntry::Separator,
        ];
        if !self.folders {
            entries.push(MenuEntry::item("Show in Folders", "", command(PageOp::Show)));
        }
        entries.extend([
            MenuEntry::item("Copy link", "", command(PageOp::CopyLink)),
            MenuEntry::item("Export…", "", ExportNotes),
            MenuEntry::item("Open the file in Code", "", command(PageOp::OpenSource)),
            MenuEntry::item(if self.narrow { "Full width" } else { "Narrow page" }, "", command(PageOp::Width)),
        ]);
        if zim_installed() {
            entries.push(MenuEntry::item("Open in Zim", "", command(PageOp::OpenInZim)));
        }
        entries.push(MenuEntry::Separator);
        entries.push(MenuEntry::item("Delete…", "", command(PageOp::Delete)));
        entries
    }

    fn page_command(&mut self, command: &PageCommand, window: &mut Window, cx: &mut Context<Self>) {
        // Saving it may rename it, if its title changed.
        let is_open = self.page() == Some(command.page.as_str());
        self.finish_page(cx);
        let page = match self.page() {
            Some(page) if is_open => page.to_string(),
            _ => command.page.clone(),
        };
        match command.op {
            PageOp::Open => self.open_page(&page, Vec::new(), true, window, cx),
            PageOp::NewIn => self.start_note(Some(page), "", window, cx),
            PageOp::Show => {
                self.unfold(&page);
                self.show_folders(true, window, cx);
            }
            PageOp::Pin => {
                match self.pinned.iter().position(|pin| *pin == page) {
                    Some(index) => _ = self.pinned.remove(index),
                    None => self.pinned.push(page),
                }
                self.save_state();
                self.make_rows();
            }
            PageOp::Width => {
                self.narrow = !self.narrow;
                let narrow = self.narrow;
                self.update_state(|state| state.narrow_page = narrow);
                if let Some(open) = &self.open {
                    open.editor.update(cx, |editor, cx| editor.set_narrow(narrow, cx));
                }
            }
            PageOp::Rename => {
                self.confirm_delete = None;
                self.input = Some((page.clone(), LineInput::new(page)));
                self.focus_box(window, cx);
            }
            PageOp::Duplicate => match self.notebook.duplicate(&page) {
                Ok(copy) => self.open_page(&copy, Vec::new(), true, window, cx),
                Err(error) => self.failed(format!("Could not duplicate {page}: {error:#}"), cx),
            },
            PageOp::CopyLink => {
                let link = format!("[[{page}]]");
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(link.clone()));
                cx.emit(NotesEvent::Toast(Toast::done(format!("Copied {link}"))));
            }
            PageOp::OpenSource => cx.emit(NotesEvent::OpenFile(self.notebook.path_of(&page), 0)),
            PageOp::OpenInZim => self.open_in_zim(Some(&page), cx),
            PageOp::Delete => {
                self.input = None;
                self.confirm_delete = Some(page);
                self.focus_box(window, cx);
            }
        }
        cx.notify();
    }

    fn submit_name(&mut self, cx: &mut Context<Self>) {
        let Some((old, input)) = self.input.take() else { return };
        let new = input.text().trim().trim_matches(':').to_string();
        if new.is_empty() || new == old {
            return;
        }
        if let Err(error) = self.rename_page(&old, &new, cx) {
            self.failed(format!("Could not rename {old}: {error:#}"), cx);
        }
    }

    fn delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.confirm_delete.take() else { return };
        let gone = |other: &str| other == name || other.starts_with(&format!("{name}:"));
        let open_goes = self.page().is_some_and(gone);
        // The next note is shown instead.
        let next = self.rows.iter().position(|row| self.row_name(row) == Some(name.as_str())).filter(|_| open_goes).and_then(|at| {
            let note = |row: &Row| {
                let is_note = !matches!(row, Row::Folder { note: None, .. });
                self.row_name(row).filter(|other| is_note && !gone(other)).map(str::to_string)
            };
            let after = self.rows[at + 1..].iter().find_map(note);
            after.or_else(|| self.rows[..at].iter().rev().find_map(note))
        });
        match self.notebook.delete(&name) {
            Ok(deleted) => {
                if open_goes {
                    self.open = None;
                }
                self.on_folder = None;
                self.pinned.retain(|pin| !gone(pin));
                self.unfolded.retain(|folder| !gone(folder));
                self.save_state();
                let place = match deleted {
                    nt_project::file_ops::Deleted::ToTrash => "to the trash",
                    nt_project::file_ops::Deleted::ForGood => "for good",
                };
                cx.emit(NotesEvent::Toast(Toast::done(format!("Deleted {name} ({place})"))));
            }
            Err(error) => return self.failed(format!("Could not delete {name}: {error:#}"), cx),
        }
        self.refresh(cx);
        if let Some(next) = next {
            self.open_page(&next, self.words(), false, window, cx);
        }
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
            Err(error) => self.failed(format!("Could not start Zim: {error}"), cx),
        }
    }

    // ----- Rendering ----------------------------------------------------------------------------------

    /// The notebook's name, and the button for a new note.
    fn render_top(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_between()
            .gap_3()
            .h(px(44.0))
            .px_2()
            .bg(chrome::bar_background())
            .text_sm()
            .child(self.render_notebook_title(cx))
            .when(self.notebook.root().is_dir(), |top| {
                top.child(
                    chrome::button("notes-new", "New note")
                        .h(px(28.0))
                        .gap_2()
                        .child(div().text_xs().text_color(chrome::hint_text()).child(new_note_key()))
                        .on_click(cx.listener(|this, _, window, cx| this.new_here(window, cx))),
                )
            })
            .into_any_element()
    }

    fn render_box(&self, focused: bool, cx: &mut Context<Self>) -> AnyElement {
        let empty = self.query.text().is_empty();
        let typed = if focused && self.input.is_none() && self.confirm_delete.is_none() {
            self.query.render(chrome::text()).into_any_element()
        } else {
            div().text_color(chrome::text()).child(self.query.text().to_string()).into_any_element()
        };
        div()
            .id("notes-find")
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_2()
            .mx_2()
            .mb_1()
            .h(px(36.0))
            .px_2p5()
            .rounded(px(8.0))
            .border_1()
            .border_color(if focused { chrome::accent() } else { chrome::divider() })
            .bg(chrome::window_background())
            .cursor_text()
            .child(Icon::Search.draw_sized(chrome::hint_text(), 14.0))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .child(typed)
                    .when(empty, |line| line.child(div().truncate().text_color(chrome::hint_text()).child("Find or write a note"))),
            )
            .map(|line| {
                if empty {
                    return line.child(div().flex_shrink_0().text_xs().text_color(chrome::hint_text()).child("Ctrl+P"));
                }
                line.child(
                    div()
                        .id("notes-find-clear")
                        .flex_shrink_0()
                        .p_1()
                        .rounded_md()
                        .cursor_pointer()
                        .hover(|cross| cross.bg(chrome::divider()))
                        .child(Icon::Close.draw_sized(chrome::hint_text(), 12.0))
                        .on_click(cx.listener(|this, _, window, cx| {
                            cx.stop_propagation();
                            this.end_search(window, cx);
                            this.focus_box(window, cx);
                        })),
                )
            })
            .on_click(cx.listener(|this, _, window, cx| this.focus_box(window, cx)))
            .into_any_element()
    }

    /// Under the box: the new name being typed, or whether to delete.
    fn render_question(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let card = || {
            div()
                .flex()
                .flex_col()
                .flex_shrink_0()
                .gap_2()
                .mx_2()
                .my_1()
                .p_3()
                .rounded(px(8.0))
                .bg(chrome::window_background())
                .text_color(chrome::text())
        };
        if let Some((old, input)) = &self.input {
            return Some(
                card()
                    .child(format!("Rename or move “{}”", leaf(old)))
                    .child(div().p_1p5().rounded_md().border_1().border_color(chrome::accent()).overflow_hidden().child(input.render(chrome::text())))
                    .child(div().text_xs().text_color(chrome::hint_text()).child("Folder:Name puts it under another note. Enter renames, Esc leaves it."))
                    .into_any_element(),
            );
        }
        let name = self.confirm_delete.as_ref()?;
        let and = match self.notebook.sub_pages(name) {
            0 => String::new(),
            1 => ", and the note under it".to_string(),
            count => format!(", and the {count} notes under it"),
        };
        Some(
            card()
                .child(format!("Delete “{}”{and}?", leaf(name)))
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            chrome::button("notes-delete", "Delete")
                                .h(px(28.0))
                                .text_color(chrome::error_text())
                                .on_click(cx.listener(|this, _, window, cx| this.delete(window, cx))),
                        )
                        .child(chrome::quiet_button("notes-keep", "Keep it").h(px(28.0)).on_click(cx.listener(|this, _, _, cx| {
                            this.confirm_delete = None;
                            cx.notify();
                        }))),
                )
                .into_any_element(),
        )
    }

    /// The rows in sight, with room for the others above and below.
    fn render_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let top = -f32::from(self.scroll.offset().y);
        let height = match f32::from(self.scroll.bounds().size.height) {
            height if height > 0.0 => height,
            _ => 1200.0, // Not drawn yet.
        };
        let chosen = self.chosen();
        let words = self.words();
        let now = jiff::Zoned::now();
        let (mut y, mut above, mut below) = (0.0, 0.0, 0.0);
        let mut rows = Vec::new();
        for (index, row) in self.rows.iter().enumerate() {
            let end = y + row.height();
            if end < top - 200.0 {
                above += row.height();
            } else if y > top + height + 200.0 {
                below += row.height();
            } else {
                rows.push(self.render_row(index, row, chosen == Some(index), &words, &now, cx));
            }
            y = end;
        }
        let list = div()
            .id("notes-list")
            .flex()
            .flex_col()
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .px_2()
            // The rows end before the scrollbar.
            .when(scrollbar::scrolls(&self.scroll), |list| list.pr(px(scrollbar::WIDTH + 2.0)))
            .child(div().flex_shrink_0().h(px(above)))
            .children(rows)
            .child(div().flex_shrink_0().h(px(below + 8.0)))
            .when(self.folders && self.query.text().trim().is_empty(), |list| list.child(self.render_top_drop(cx)));
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .child(list)
            .child(scrollbar::view_scrollbar("notes-list-scrollbar", &self.scroll, &self.scroll_grab))
            .into_any_element()
    }

    fn render_row(&self, index: usize, row: &Row, chosen: bool, words: &[String], now: &jiff::Zoned, cx: &mut Context<Self>) -> AnyElement {
        let base = div().id(("notes-row", index)).flex().flex_shrink_0().h(px(row.height())).px_2p5();
        match row {
            Row::Group(name) => base.items_end().pb_1().text_xs().text_color(chrome::hint_text()).child(*name).into_any_element(),
            Row::New(title) => base
                .items_center()
                .gap_2()
                .rounded(px(8.0))
                .cursor_pointer()
                .when(chosen, |row| row.bg(chrome::divider()))
                .hover(|row| row.bg(Hsla::from(chrome::divider()).opacity(0.6)))
                .child(Icon::Plus.draw_sized(chrome::accent(), 14.0))
                .child(div().flex_1().min_w_0().truncate().text_color(chrome::text()).child(format!("New note “{title}”")))
                .child(div().flex_shrink_0().text_xs().text_color(chrome::hint_text()).child(if chosen { "Enter" } else { "Shift+Enter" }))
                .on_click(cx.listener(|this, _, window, cx| this.write_new(window, cx)))
                .into_any_element(),
            Row::Folder { .. } | Row::Leaf(..) | Row::Draft(_) => self.render_tree_row(index, row, chosen, cx),
            Row::Note(note, found) => {
                let note = &self.notes[*note];
                let (name, other) = (note.name.clone(), note.name.clone());
                let pinned = self.pinned.contains(&note.name);
                let line = near_match(&found.clone().unwrap_or_else(|| note.preview()), words);
                // Where it is, then what it says.
                let line = match parent(&note.name).map(folders::path_text) {
                    Some(folder) if line.is_empty() => folder,
                    Some(folder) => format!("{folder}  ·  {line}"),
                    None => line,
                };
                base.flex_col()
                    .justify_center()
                    .gap_0p5()
                    .rounded(px(8.0))
                    .cursor_pointer()
                    .when(chosen, |row| row.bg(chrome::divider()))
                    .hover(|row| row.bg(Hsla::from(chrome::divider()).opacity(0.6)))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(chrome::text())
                                    .child(marked(leaf(&note.name), words)),
                            )
                            .when(pinned, |line| line.child(Icon::Pin.draw_sized(chrome::hint_text(), 12.0)))
                            .child(div().flex_shrink_0().text_xs().text_color(chrome::hint_text()).child(when(note.modified, now).1)),
                    )
                    .child(div().truncate().text_xs().text_color(chrome::hint_text()).child(marked(&line, words)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.on_new = false;
                        this.open_page(&name, this.words(), true, window, cx);
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            this.on_new = false;
                            this.open_page(&other, this.words(), false, window, cx);
                            cx.emit(NotesEvent::PageMenu(event.position, other.clone()));
                        }),
                    )
                    .into_any_element()
            }
        }
    }

    fn render_sidebar(&self, focused: bool, cx: &mut Context<Self>) -> AnyElement {
        let finding = !self.query.text().trim().is_empty();
        div()
            .id("notes-sidebar")
            .key_context(crate::line_input::key_context(Some("NotesBox"), "NotesList"))
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::copy))
            .flex()
            .flex_col()
            .w(px(self.sidebar_width))
            .flex_shrink_0()
            .h_full()
            .bg(chrome::bar_background())
            .text_sm()
            .child(self.render_box(focused, cx))
            .child(self.render_switch(cx))
            .children(self.render_question(cx))
            .when(self.rows.is_empty(), |list| {
                list.child(div().px_4().py_2().text_color(chrome::hint_text()).child("No notes yet. Type a title and press Enter."))
            })
            .child(self.render_list(cx))
            .when(finding && focused, |list| {
                list.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .flex_shrink_0()
                        .gap_x_3()
                        .gap_y_1()
                        .px_4()
                        .py_2()
                        .text_xs()
                        .text_color(chrome::hint_text())
                        .child(chrome::key_hint("Open", "Enter"))
                        .child(chrome::key_hint("Next result", "Down"))
                        .child(chrome::key_hint("Back", "Esc")),
                )
            })
            .into_any_element()
    }

    /// Above the page: what it's under, whether it's saved, and its menu.
    fn render_page_header(&self, open: &OpenPage, cx: &mut Context<Self>) -> AnyElement {
        let folder = open.name.as_deref().map_or(open.under.as_deref(), parent);
        let state = match &open.name {
            None => "New note",
            Some(_) if open.is_saved(cx) => "Saved",
            Some(_) => "Saving…",
        };
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_3()
            .h(px(36.0))
            .pl_2p5()
            .pr_2()
            .text_xs()
            .text_color(chrome::hint_text())
            .child(self.render_path(folder, cx))
            .child(div().flex_shrink_0().child(state))
            .when_some(open.name.clone(), |header, name| {
                header.child(
                    div()
                        .id("notes-page-menu")
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(26.0))
                        .rounded_md()
                        .cursor_pointer()
                        .hover(|button| button.bg(chrome::divider()))
                        .child(Icon::More.draw(chrome::bar_text()))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |_, event: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                cx.emit(NotesEvent::PageMenu(event.position, name.clone()));
                            }),
                        ),
                )
            })
            .into_any_element()
    }
}

impl Render for NotesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus_handle.is_focused(window);
        let there = self.notebook.root().is_dir();
        let page = div().flex().flex_col().flex_1().min_w_0().h_full();
        let page = match &self.open {
            _ if !there => self.render_no_notebook(cx),
            Some(open) => page
                .child(self.render_page_header(open, cx))
                .child(div().flex_1().min_h_0().child(open.editor.clone()))
                .into_any_element(),
            None => page
                .items_center()
                .justify_center()
                .gap_3()
                .child(div().text_color(chrome::hint_text()).child("Notes are plain text files that Zim can open too."))
                .child(
                    chrome::primary_button("notes-first", "Write a note")
                        .h(px(32.0))
                        .on_click(cx.listener(|this, _, window, cx| this.new_note("", window, cx))),
                )
                .into_any_element(),
        };
        div()
            .key_context("Notes")
            .when_some(self.family.clone(), |view, family| view.font_family(family))
            // The menus' commands, wherever the keyboard is.
            .on_action(cx.listener(Self::page_command))
            .on_action(cx.listener(Self::notebook_command))
            .on_action(cx.listener(|this, _: &NewNote, window, cx| this.new_here(window, cx)))
            .on_action(cx.listener(|this, _: &ToggleNotesFolders, window, cx| this.toggle_folders(window, cx)))
            .flex()
            .flex_col()
            .size_full()
            .bg(chrome::window_background())
            .child(self.render_top(cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .when(there, |body| body.child(self.render_sidebar(focused, cx)).child(self.render_resize_handle(cx)))
                    .child(page),
            )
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
            .on_drag(Resize::<SidebarResize>::new(self.sidebar_width), Resize::begin)
            .on_drag_move(cx.listener(|this, event: &gpui::DragMoveEvent<Resize<SidebarResize>>, window, cx| {
                let max = (f32::from(window.viewport_size().width) - VIEW_BAR_WIDTH - PAGE_MIN_WIDTH).max(SIDEBAR_MIN_WIDTH);
                let width = event.drag(cx).width(event.event.position).clamp(SIDEBAR_MIN_WIDTH, max);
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

fn new_note_key() -> &'static str {
    if cfg!(target_os = "macos") { "Cmd+N" } else { "Ctrl+N" }
}

/// The list's rows: the pinned notes (in the order they were pinned), then
/// the others by when they changed.
fn grouped(notes: &[Note], pinned: &[String], now: &jiff::Zoned) -> Vec<Row> {
    let mut rows = Vec::new();
    let pins: Vec<usize> = pinned.iter().filter_map(|pin| notes.iter().position(|note| note.name == *pin)).collect();
    if !pins.is_empty() {
        rows.push(Row::Group("Pinned"));
        rows.extend(pins.iter().map(|&index| Row::Note(index, None)));
    }
    let mut last = "";
    for (index, note) in notes.iter().enumerate().filter(|(index, _)| !pins.contains(index)) {
        let (group, _) = when(note.modified, now);
        if group != last {
            rows.push(Row::Group(group));
            last = group;
        }
        rows.push(Row::Note(index, None));
    }
    rows
}

/// When a note changed: its group, and as it's written beside it (10:42,
/// Mon, 12 Dec, 12 Dec 2025).
fn when(modified: SystemTime, now: &jiff::Zoned) -> (&'static str, String) {
    let Ok(modified) = jiff::Timestamp::try_from(modified) else { return ("Earlier", String::new()) };
    let modified = modified.to_zoned(now.time_zone().clone());
    let days = now.date().since(modified.date()).map_or(i32::MAX, |span| span.get_days());
    match days {
        ..=0 => ("Today", modified.strftime("%H:%M").to_string()),
        1..=6 => ("This week", modified.strftime("%a").to_string()),
        _ if modified.year() == now.year() => ("Earlier", modified.strftime("%-d %b").to_string()),
        _ => ("Earlier", modified.strftime("%-d %b %Y").to_string()),
    }
}

/// Where the words are in `text`, in order, not overlapping.
fn matches(text: &str, words: &[String]) -> Vec<Range<usize>> {
    let mut found: Vec<Range<usize>> = words.iter().flat_map(|word| find_word(text, word)).collect();
    found.sort_by_key(|range| (range.start, std::cmp::Reverse(range.end)));
    let mut end = 0;
    found.retain(|range| {
        let apart = range.start >= end;
        if apart {
            end = range.end;
        }
        apart
    });
    found
}

/// `text` with the words marked.
fn marked(text: &str, words: &[String]) -> StyledText {
    let mark = HighlightStyle {
        color: Some(chrome::text().into()),
        background_color: Some(Hsla::from(chrome::accent()).opacity(0.35)),
        ..Default::default()
    };
    let marks: Vec<_> = matches(text, words).into_iter().map(|range| (range, mark)).collect();
    StyledText::new(text.to_string()).with_highlights(marks)
}

/// A long line, from a little before the first match, so that it's seen.
fn near_match(line: &str, words: &[String]) -> String {
    const BEFORE: usize = 16;
    let first = matches(line, words).first().map_or(0, |range| range.start);
    let start = line[..first].char_indices().rev().nth(BEFORE).map_or(0, |(index, _)| index);
    if start == 0 { line.to_string() } else { format!("…{}", line[start..].trim_start()) }
}

/// Whether Zim is installed (on the `PATH`).
pub fn zim_installed() -> bool {
    std::env::var_os("PATH").is_some_and(|paths| std::env::split_paths(&paths).any(|folder| folder.join("zim").is_file()))
}

/// The notebook folder from the settings (`notebook = "~/Notebooks/Work"`),
/// else the one Zim opens (see [`Notebook::default_root`]).
pub fn notebook_root(setting: Option<&str>) -> PathBuf {
    match setting.map(str::trim).filter(|setting| !setting.is_empty()) {
        Some(path) => match path.strip_prefix("~/") {
            Some(rest) => dirs::home_dir().unwrap_or_default().join(rest),
            None => Path::new(path).to_path_buf(),
        },
        None => Notebook::default_root(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zoned(text: &str) -> jiff::Zoned {
        text.parse().unwrap()
    }

    #[test]
    fn when_notes_changed() {
        let now = zoned("2026-12-22T12:00:00[Europe/Rome]");
        let at = |text: &str| when(zoned(text).timestamp().into(), &now);
        assert_eq!(at("2026-12-22T10:42:00[Europe/Rome]"), ("Today", "10:42".into()));
        assert_eq!(at("2026-12-21T23:59:00[Europe/Rome]"), ("This week", "Mon".into()));
        assert_eq!(at("2026-12-16T08:00:00[Europe/Rome]"), ("This week", "Wed".into()));
        assert_eq!(at("2026-12-12T08:00:00[Europe/Rome]"), ("Earlier", "12 Dec".into()));
        assert_eq!(at("2026-10-01T08:00:00[Europe/Rome]"), ("Earlier", "1 Oct".into()));
        assert_eq!(at("2025-12-12T08:00:00[Europe/Rome]"), ("Earlier", "12 Dec 2025".into()));
    }

    #[test]
    fn matches_are_near_and_apart() {
        let words = |text: &str| text.split(' ').map(str::to_string).collect::<Vec<_>>();
        assert_eq!(matches("the USB usbd", &words("usb usbd")), [4..7, 8..12]);
        let line = "a long line with many words before the kernel";
        assert_eq!(near_match(line, &words("kernel")), "…words before the kernel");
        assert_eq!(near_match(line, &words("long")), line);
    }
}
