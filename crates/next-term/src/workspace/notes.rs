//! Notes: a Zim notebook (see `notebook.rs` and `notes_view.rs`).
//!
//! - **Add to notes** (right-click menu of terminals and files, `SPC n a`)
//!   asks for a page (type to find one, or a new name to make it) and adds
//!   the selected text at its end, under a heading with the time and where
//!   it came from (`path:lines`, or the terminal and its folder).
//! - **Notes** (the bar, `SPC n n`) shows the notebook: its pages, a
//!   search over all of them, and the page you're on.
//! - **Export page…** (the page's right-click menu, `SPC n e`) saves the
//!   page as plain text (without Zim's header) where you choose.

use std::path::{Path, PathBuf};

use gpui::{AppContext as _, Context, Entity, Focusable as _, Pixels, Point, Window};

use super::{PaneView, Workspace};
use crate::actions::{
    AddToNotes, Copy, Cut, ExportNotes, InsertDateTime, Paste, Redo, SearchBuffer, SearchProject, SelectAll,
    ShowNotes, Undo,
};
use crate::context_menu::MenuEntry;
use crate::notebook;
use crate::notes_view::{EditorSettings, NotesEvent, NotesView};
use crate::picker::{PickTarget, Picker, PickerItem, PickerKind};
use crate::toast::Toast;

/// `path` with the home folder as `~`.
fn tilde(path: &Path) -> String {
    match dirs::home_dir().and_then(|home| path.strip_prefix(home).ok().map(Path::to_path_buf)) {
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

impl Workspace {
    /// The editor settings the notes' page uses.
    pub(super) fn notes_settings(&self) -> EditorSettings {
        EditorSettings {
            font: crate::font::FontSettings::from_config(&self.config),
            syntax: self.syntax.clone(),
            show_whitespace: self.config.editor.render_whitespace,
            keymap: self.keymap,
        }
    }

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
        let settings = self.notes_settings();
        self.notes.update(cx, |notes, cx| {
            notes.set_settings(settings, cx);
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
            NotesEvent::TreeMenu(position, page) => {
                let entries = self.notes.read(cx).tree_menu(page.as_deref());
                self.show_menu(None, entries, *position, window, cx);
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
        let mut entries = vec![
            MenuEntry::item("Cut", "", Cut),
            MenuEntry::item("Copy", "", Copy),
            MenuEntry::item("Paste", "", Paste),
            MenuEntry::item("Select all", "", SelectAll),
            MenuEntry::Separator,
            MenuEntry::item("Undo", "", Undo),
            MenuEntry::item("Redo", "", Redo),
            MenuEntry::item("Find in page…", "SPC s s", SearchBuffer),
            MenuEntry::item("Search all pages…", "SPC /", SearchProject),
            MenuEntry::Separator,
            MenuEntry::item("Insert date and time", "Ctrl+D", InsertDateTime),
            MenuEntry::Separator,
            MenuEntry::item("Export page…", "SPC n e", ExportNotes),
        ];
        if crate::notes_view::zim_installed() {
            entries.push(MenuEntry::item("Open in Zim", "", OpenInZim));
        }
        entries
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

    /// Ctrl+P / `SPC p f` in Notes: go to a page (a new name makes it).
    pub(super) fn find_notes_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pending_note = None;
        self.show_notes_pages(PickerKind::NotesGoTo, window, cx);
    }

    /// The pages to pick from: the open one first (notes on one subject
    /// tend to come together), then the tabs, then the rest.
    fn show_notes_pages(&mut self, kind: PickerKind, window: &mut Window, cx: &mut Context<Self>) {
        let notes = self.notes.read(cx);
        let open = notes.page().map(str::to_string);
        let rank = |name: &str| match notes.tabs().iter().position(|tab| tab == name) {
            _ if open.as_deref() == Some(name) => 0,
            Some(index) => 1 + index,
            None => usize::MAX,
        };
        let mut items: Vec<PickerItem> = notes
            .pages()
            .iter()
            .map(|page| PickerItem { label: page.name.clone(), detail: String::new(), target: PickTarget::NotesPage(page.name.clone()) })
            .collect();
        items.sort_by_key(|item| rank(&item.label));
        let picker = cx.new(|cx| Picker::items(kind, items, cx));
        self.show_picker_entity(picker, window, cx);
    }

    /// A page was picked: the waiting note goes there, or it's opened.
    pub(super) fn notes_page_picked(&mut self, page: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending_note.is_some() {
            self.focus_active_pane(window, cx);
            return self.add_note_to(page, cx);
        }
        if let Err(error) = notebook::clean_name(page) {
            return self.show_toast(Toast::failed(format!("{error:#}")), cx);
        }
        self.notes.update(cx, |notes, cx| notes.open_page(page, None, window, cx));
    }

    /// A page was picked for the waiting note.
    pub(super) fn add_note_to(&mut self, page: &str, cx: &mut Context<Self>) {
        let Some((note, lines)) = self.pending_note.take() else { return };
        let result = self.notes.update(cx, |notes, cx| notes.append(page, &note, cx));
        let what = if lines == 1 { "1 line".to_string() } else { format!("{lines} lines") };
        let toast = match result {
            Ok(page) => Toast::done(format!("Added {what} to {page} (SPC n n)")),
            Err(error) => Toast::failed(format!("Could not add to the notes: {error:#}")),
        };
        self.show_toast(toast, cx);
    }

    /// `SPC n e` / the page's menu: saves the open page as plain text
    /// where you choose.
    pub(super) fn export_notes(&mut self, _: &ExportNotes, window: &mut Window, cx: &mut Context<Self>) {
        let notes = self.notes.read(cx);
        let Some(page) = notes.page().map(str::to_string) else {
            return self.show_toast(Toast::failed("Open a page in Notes first"), cx);
        };
        let path = notes.notebook().path_of(&page);
        if let Some(editor) = notes.editor().cloned() {
            editor.update(cx, |editor, cx| editor.save_now(cx));
        }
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

    /// The page's menu: opens the notebook, at the page, in Zim.
    pub(super) fn open_in_zim(&mut self, _: &OpenInZim, _: &mut Window, cx: &mut Context<Self>) {
        self.notes.update(cx, |notes, cx| {
            let page = notes.page().map(str::to_string);
            notes.open_in_zim(page.as_deref(), cx);
        });
    }
}

gpui::actions!(workspace, [OpenInZim]);
