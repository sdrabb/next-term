//! Notes: a Zim notebook (see `notebook.rs` and `notes_view.rs`).
//!
//! - **Add to notes** (right-click menu of terminals and files, `SPC n a`)
//!   asks for a note (type to find one, or a new name to make it) and adds
//!   the selected text at its end, under a heading with the time and where
//!   it came from (`path:lines`, or the terminal and its folder).
//! - **Notes** (the bar, Alt+4, F12, `SPC n n`) shows the notebook: a box
//!   to find or write a note, the notes, and the one open.
//! - **Export…** (the note's ⋯ menu, `SPC n e`) saves it as plain text
//!   (without Zim's header) where you choose.
//!
//! The quick note, from anywhere, is in `quick_note.rs`.

use std::path::{Path, PathBuf};

use gpui::{AppContext as _, Context, Entity, Focusable as _, Pixels, Point, Window};

use nt_editor::Position;

use super::{PaneView, Workspace};
use crate::actions::{
    AddToNotes, Copy, Cut, ExportNotes, InsertDateTime, Paste, Redo, SelectAll, ShowNotes, TickBox, Undo,
};
use crate::context_menu::MenuEntry;
use crate::notebook;
use crate::notes_view::{NotesEvent, NotesView};
use crate::picker::{PickTarget, Picker, PickerItem, PickerKind};
use crate::toast::Toast;

/// `path` with the home folder as `~`.
pub(super) fn tilde(path: &Path) -> String {
    match dirs::home_dir().and_then(|home| path.strip_prefix(home).ok().map(Path::to_path_buf)) {
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

impl Workspace {
    /// The bar's Notes button / `SPC n n`: shows the notebook, or leaves it.
    pub(super) fn toggle_notes(&mut self, _: &ShowNotes, window: &mut Window, cx: &mut Context<Self>) {
        if self.showing_notes {
            self.hide_changes(window, cx);
        } else {
            self.show_notes(window, cx);
        }
    }

    pub(super) fn show_notes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.in_full_view() {
            self.hide_changes(window, cx);
        }
        self.showing_notes = true;
        let mono = crate::font::FontSettings::from_config(&self.config).family;
        self.notes.update(cx, |notes, cx| {
            notes.set_mono(mono, cx);
            notes.shown(window, cx);
        });
        window.focus(&self.notes.focus_handle(cx), cx);
        window.set_window_title("Notes");
        cx.notify();
    }

    /// Marks the notebook hidden (without moving the focus); saves the page.
    pub(super) fn leave_notes(&mut self, cx: &mut Context<Self>) {
        if self.showing_notes {
            self.showing_notes = false;
            self.notes.update(cx, |notes, cx| notes.hidden(cx));
        }
    }

    /// Requests from the notebook.
    pub(super) fn on_notes_event(
        &mut self,
        _: &Entity<NotesView>,
        event: &NotesEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            NotesEvent::Toast(toast) => self.show_toast(toast.clone(), cx),
            NotesEvent::ContextMenu(position) => self.show_notes_menu(*position, window, cx),
            NotesEvent::PageMenu(position, page) => {
                let entries = self.notes.read(cx).page_menu(page);
                self.show_menu(None, entries, *position, window, cx);
            }
            NotesEvent::FolderMenu(position, folder) => {
                let entries = self.notes.read(cx).folder_menu(folder);
                self.show_menu(None, entries, *position, window, cx);
            }
            NotesEvent::OpenFile(path, line) => {
                self.hide_changes(window, cx);
                if let Some(editor) = self.open_file(path.clone(), window, cx) {
                    editor.update(cx, |editor, cx| editor.go_to(Position::new(*line, 0), cx));
                }
            }
            NotesEvent::NotebookMenu(position) => {
                let entries = self.notes.read(cx).notebook_menu();
                self.show_menu(None, entries, *position, window, cx);
            }
            NotesEvent::Close => self.hide_changes(window, cx),
        }
    }

    /// The menu of a notes page.
    pub(super) fn notes_menu_entries(&self) -> Vec<MenuEntry> {
        vec![
            MenuEntry::item("Cut", "", Cut),
            MenuEntry::item("Copy", "", Copy),
            MenuEntry::item("Paste", "", Paste),
            MenuEntry::item("Select all", "", SelectAll),
            MenuEntry::Separator,
            MenuEntry::item("Undo", "", Undo),
            MenuEntry::item("Redo", "", Redo),
            MenuEntry::item("Tick, or make a checkbox", "Ctrl+Enter", TickBox),
            MenuEntry::item("Insert date and time", "Ctrl+D", InsertDateTime),
        ]
    }

    fn show_notes_menu(&mut self, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let entries = self.notes_menu_entries();
        self.show_menu(None, entries, position, window, cx);
    }

    /// Right-click "Add to notes" / `SPC n a`: asks which page the focused
    /// pane's selected text (in a file with nothing selected: the cursor's
    /// line) goes to.
    pub(super) fn add_to_notes(&mut self, _: &AddToNotes, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pane) = self.views.focused_pane() else { return };
        let (source, text) = match self.panes.get(&pane).map(|pane| &pane.view) {
            Some(PaneView::Terminal(terminal)) => {
                let Some(text) = terminal.read(cx).selected_text() else {
                    return self.show_toast(Toast::failed("Select some text first"), cx);
                };
                let mut source = format!("terminal “{}”", self.pane_title(pane, cx));
                if let Some(folder) = self.terminal_folder(pane, cx).filter(|folder| !folder.is_empty()) {
                    source.push_str(&format!(" in {}", tilde(Path::new(&folder))));
                }
                (source, text)
            }
            Some(PaneView::Editor(editor)) => {
                let editor = editor.read(cx);
                let Some(excerpt) = editor.excerpt() else {
                    return self.show_toast(Toast::failed("Select some text first"), cx);
                };
                let lines = if excerpt.first == excerpt.last {
                    excerpt.first.to_string()
                } else {
                    format!("{}-{}", excerpt.first, excerpt.last)
                };
                (format!("{}:{lines}", tilde(editor.path())), excerpt.text)
            }
            None => return,
        };
        let time = jiff::Zoned::now().strftime("%Y-%m-%d %H:%M").to_string();
        let lines = text.trim_end().lines().count();
        self.pending_note = Some((notebook::note(&time, &source, &text), lines));

        self.show_notes_pages(PickerKind::NotesPages, window, cx);
    }

    /// The notes to pick from: the open one first (notes on one subject
    /// tend to come together), then the last changed.
    pub(super) fn show_notes_pages(&mut self, kind: PickerKind, window: &mut Window, cx: &mut Context<Self>) {
        self.notes.update(cx, |notes, cx| notes.refresh(cx));
        let notes = self.notes.read(cx);
        let open = notes.page().map(str::to_string);
        let mut items: Vec<PickerItem> = notes
            .notes()
            .iter()
            .map(|note| PickerItem { label: note.name.clone(), detail: String::new(), target: PickTarget::NotesPage(note.name.clone()) })
            .collect();
        items.sort_by_key(|item| open.as_deref() != Some(item.label.as_str()));
        let picker = cx.new(|cx| Picker::items(kind, items, cx));
        self.show_picker_entity(picker, window, cx);
    }

    /// A page was picked: the waiting note goes there.
    pub(super) fn notes_page_picked(&mut self, page: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_active_pane(window, cx);
        self.add_note_to(page, cx);
    }

    /// A page was picked for the waiting note.
    pub(super) fn add_note_to(&mut self, page: &str, cx: &mut Context<Self>) {
        let Some((note, lines)) = self.pending_note.take() else { return };
        let result = self.notes.update(cx, |notes, cx| notes.append(page, &note, cx));
        let what = if lines == 1 { "1 line".to_string() } else { format!("{lines} lines") };
        let toast = match result {
            Ok(page) => Toast::done(format!("Added {what} to “{page}”")),
            Err(error) => Toast::failed(format!("Could not add to the notes: {error:#}")),
        };
        self.show_toast(toast, cx);
    }

    /// `SPC n e` / the page's menu: saves the open page as plain text
    /// where you choose.
    pub(super) fn export_notes(&mut self, _: &ExportNotes, window: &mut Window, cx: &mut Context<Self>) {
        self.notes.update(cx, |notes, cx| notes.save(cx));
        let notes = self.notes.read(cx);
        let Some(page) = notes.page().map(str::to_string) else {
            return self.show_toast(Toast::failed("Open a note first"), cx);
        };
        let path = notes.notebook().path_of(&page);
        let folder = dirs::document_dir().or_else(dirs::home_dir).unwrap_or_else(|| PathBuf::from("."));
        let name = format!("{}.txt", page.replace(':', " - "));
        let chosen = cx.prompt_for_new_path(&folder, Some(&name));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(target))) = chosen.await else { return };
            let result = std::fs::read_to_string(&path).and_then(|text| std::fs::write(&target, notebook::without_header(&text)));
            this.update(cx, |this, cx| {
                let toast = match result {
                    Ok(()) => Toast::done(format!("Exported {page} to {}", tilde(&target))),
                    Err(error) => Toast::failed(format!("Could not export {page}: {error}")),
                };
                this.show_toast(toast, cx);
            })
            .ok();
        })
        .detach();
    }
}
