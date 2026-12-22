//! The page open in the Notes view: opening it, saving it by itself, and
//! keeping its name the same as its title.
//!
//! - A **new note** has no file until it has a title and the cursor left
//!   it. Without a title, its first words become one when it's left.
//! - A **title changed** renames the page once the cursor leaves it (if the
//!   page was named after it), and the links to it follow.
//! - A page **changed on disk** (in Zim, say) is read again. If it has
//!   changes here too, both are kept: what the file had becomes a note
//!   beside it.

use std::path::PathBuf;
use std::time::Duration;

use gpui::{AppContext as _, Context, Entity, Focusable as _, Subscription, Window};

use super::page_editor::{PageEditor, PageEvent};
use super::page_text::{PageText, TODO};
use super::{NotesEvent, NotesView};
use crate::notebook::{self, leaf, name_for, parent};
use crate::toast::Toast;
use crate::zim_markup::{self, LinkTarget};

/// Changes are saved this long after the last one.
const AUTOSAVE_DELAY: Duration = Duration::from_millis(1000);

pub struct OpenPage {
    /// Its name; `None` for a new note that has no file yet.
    pub name: Option<String>,
    /// The page a new note goes under.
    pub under: Option<String>,
    pub editor: Entity<PageEditor>,
    /// The version of the text that's saved, and the file's text then.
    saved: u64,
    disk: String,
    /// The name its title gave it.
    titled: String,
    _events: Subscription,
}

impl OpenPage {
    pub fn is_saved(&self, cx: &gpui::App) -> bool {
        self.name.is_some() && self.editor.read(cx).text().version() == self.saved
    }
}

impl NotesView {
    /// The open page's name (a new note has none yet).
    pub fn page(&self) -> Option<&str> {
        self.open.as_ref()?.name.as_deref()
    }

    /// The page open now, or last time; if that's "To do", the last other
    /// one changed.
    pub fn last_page(&self) -> Option<String> {
        let open = self.page().map(str::to_string).or_else(|| self.saved_open_page());
        open.filter(|page| page != TODO && self.notebook.path_of(page).is_file())
            .or_else(|| Some(self.notes.iter().find(|note| note.name != TODO)?.name.clone()))
    }

    /// The file of the open page.
    pub fn page_path(&self) -> Option<PathBuf> {
        self.page().map(|page| self.notebook.path_of(page))
    }

    /// Whether you're writing in a list of checkboxes.
    pub fn cursor_in_list(&self, cx: &gpui::App) -> bool {
        self.page_focused
            && self.open.as_ref().is_some_and(|open| {
                let text = open.editor.read(cx).text();
                text.line(text.cursor().line).1.is_box()
            })
    }

    /// Opens page `name` (made if it's new), the cursor at the first of
    /// `words`; `focus`: it gets the keyboard.
    pub fn open_page(&mut self, name: &str, words: Vec<String>, focus: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.on_folder = None;
        if self.page() != Some(name) {
            self.leave_page(cx);
            let text = self.notebook.create(name).and_then(|path| Ok(std::fs::read(path)?));
            let text = match text {
                Ok(bytes) => match String::from_utf8(bytes) {
                    Ok(text) => text,
                    Err(_) => return self.failed(format!("{name} isn't a text file"), cx),
                },
                Err(error) => return self.failed(format!("Could not open {name}: {error:#}"), cx),
            };
            self.set_open(Some(name.to_string()), None, text, window, cx);
            if self.folders {
                self.unfold_to_open();
            }
            if self.notes.iter().any(|note| note.name == name) {
                self.make_rows();
            } else {
                self.refresh(cx);
            }
            self.save_state();
        }
        if let Some(open) = &self.open {
            open.editor.update(cx, |editor, cx| editor.mark(words, cx));
        }
        if focus {
            self.focus_page(window, cx);
        }
        cx.notify();
    }

    fn set_open(&mut self, name: Option<String>, under: Option<String>, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let (notebook, mono) = (self.notebook.clone(), self.mono.clone());
        let editor = cx.new(|cx| PageEditor::new(&text, notebook, name.clone(), mono, cx));
        let narrow = self.narrow;
        editor.update(cx, |editor, cx| editor.set_narrow(narrow, cx));
        let events = cx.subscribe_in(&editor, window, Self::on_page_event);
        let (saved, titled) = {
            let text = editor.read(cx).text();
            (text.version(), name_for(text.title().unwrap_or_default()))
        };
        self.open = Some(OpenPage { name, under, editor, saved, disk: text, titled, _events: events });
    }

    /// A new note, ready to type in: at its title, or below it if `title`
    /// is given (`Folder:Title` puts it under another page).
    pub fn new_note(&mut self, title: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.notebook.root().is_dir() {
            return;
        }
        self.leave_page(cx);
        self.clear_search();
        let title = title.trim();
        // "Folder:Title", but not "Release: what's left".
        let (under, title) = match title.rsplit_once(':') {
            Some((under, leaf)) if !under.is_empty() && !leaf.is_empty() && !leaf.starts_with(' ') => (Some(under), leaf),
            _ => (None, title),
        };
        let under = under.and_then(|under| notebook::clean_name(under).ok());
        self.start_note(under, title, window, cx);
    }

    /// The same, in folder `under`.
    pub(super) fn start_note(&mut self, under: Option<String>, title: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_page(cx);
        self.clear_search();
        let text = notebook::new_page(title, &jiff::Zoned::now());
        self.set_open(None, under, text, window, cx);
        if let Some(open) = self.open.as_ref().filter(|_| !title.is_empty()) {
            open.editor.update(cx, |editor, cx| editor.edit(cx, |text| text.bottom(false)));
        }
        self.on_folder = None;
        self.unfold_to_open();
        self.make_rows();
        self.scroll_to_open();
        self.focus_page(window, cx);
        cx.notify();
    }

    fn on_page_event(&mut self, _: &Entity<PageEditor>, event: &PageEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            PageEvent::Focused => {
                self.page_focused = true;
                self.before_search = None;
                self.on_folder = None;
                cx.notify();
            }
            PageEvent::Changed => {
                self.autosave_later(window, cx);
                self.title_left(cx);
            }
            PageEvent::Moved => self.title_left(cx),
            PageEvent::Link(target) => self.follow_link(target, window, cx),
            PageEvent::PasteImage(image) => self.paste_image(image, cx),
            PageEvent::ContextMenu(position) => cx.emit(NotesEvent::ContextMenu(*position)),
            PageEvent::Leave => self.focus_box(window, cx),
        }
    }

    /// Saves the page a moment after the last change.
    fn autosave_later(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.edits += 1;
        let edits = self.edits;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(AUTOSAVE_DELAY).await;
            this.update(cx, |this, cx| {
                // A new note's title may not be all there yet.
                if this.edits == edits && this.page().is_some() {
                    this.save(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// If the cursor isn't in the title: the page's name follows it.
    fn title_left(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &self.open else { return };
        let text = open.editor.read(cx).text();
        let title = name_for(text.title().unwrap_or_default());
        if text.cursor().line == 0 || title.is_empty() || (open.name.is_some() && title == open.titled) {
            return;
        }
        self.save(cx);
        self.follow_title(cx);
    }

    /// Renames the page if its title changed, and gave it its name before.
    fn follow_title(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else { return };
        let title = name_for(open.editor.read(cx).text().title().unwrap_or_default());
        let Some(name) = open.name.clone().filter(|_| !title.is_empty() && title != open.titled) else { return };
        let before = std::mem::replace(&mut open.titled, title.clone());
        if before != leaf(&name) {
            return;
        }
        let new = self.notebook.free_name(&beside(&name, &title));
        if let Err(error) = self.rename_page(&name, &new, cx) {
            self.failed(format!("Could not rename {name}: {error:#}"), cx);
        }
    }

    /// Saves the page, if it has changes. A new note gets its file (and
    /// name) if it has a title.
    pub fn save(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else { return };
        let page = open.editor.read(cx).text();
        let (version, text, title) = (page.version(), page.text(), name_for(page.title().unwrap_or_default()));
        if open.name.is_some() && version == open.saved {
            return;
        }
        let name = match (&open.name, &open.under) {
            (Some(name), _) => name.clone(),
            (None, _) if title.is_empty() => return,
            (None, Some(under)) => self.notebook.free_name(&format!("{under}:{title}")),
            (None, None) => self.notebook.free_name(&title),
        };
        let path = self.notebook.path_of(&name);
        let mut other = None;
        let written = (|| -> std::io::Result<()> {
            if let Some(folder) = path.parent() {
                std::fs::create_dir_all(folder)?;
            }
            if let Ok(theirs) = std::fs::read_to_string(&path)
                && theirs != open.disk
                && theirs != text
            {
                let copy = self.notebook.free_name(&format!("{name} (other version)"));
                std::fs::write(self.notebook.path_of(&copy), theirs)?;
                other = Some(copy);
            }
            std::fs::write(&path, &text)
        })();
        if let Err(error) = written {
            return self.failed(format!("Could not save {name}: {error}"), cx);
        }
        open.saved = version;
        open.disk = text;
        if open.name.is_none() {
            open.name = Some(name.clone());
            open.titled = title;
            open.editor.update(cx, |editor, _| editor.set_page(name.clone()));
            self.save_state();
        }
        self.refresh(cx);
        if let Some(copy) = other {
            self.failed(format!("Changed elsewhere too, so both are kept: see “{}”", leaf(&copy)), cx);
        }
    }

    /// The page is being left: saved, whatever it takes. It stays open.
    pub fn finish_page(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &self.open else { return };
        if open.name.is_none() {
            let page = open.editor.read(cx).text();
            if name_for(page.title().unwrap_or_default()).is_empty() {
                open.editor.update(cx, |editor, cx| editor.edit(cx, |text| _ = text.title_from_words()));
            }
        }
        self.save(cx);
        self.follow_title(cx);
    }

    pub(super) fn leave_page(&mut self, cx: &mut Context<Self>) {
        self.finish_page(cx);
        self.open = None;
        self.page_focused = false;
    }

    /// The notes were read again: the page follows its file, unless it has
    /// changes of its own.
    pub(super) fn follow_disk(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else { return };
        let Some(name) = open.name.clone().filter(|_| open.is_saved(cx)) else { return };
        let path = self.notebook.path_of(&name);
        match std::fs::read_to_string(&path) {
            Ok(text) if text != open.disk => {
                open.editor.update(cx, |editor, cx| editor.reload(&text, cx));
                let page = open.editor.read(cx).text();
                open.saved = page.version();
                open.titled = name_for(page.title().unwrap_or_default());
                open.disk = text;
            }
            // Deleted elsewhere: it isn't made again.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                self.open = None;
                self.page_focused = false;
            }
            _ => {}
        }
    }

    /// Page `old` (and those under it) becomes `new`; so do the links to
    /// it. Returns its name.
    pub(super) fn rename_page(&mut self, old: &str, new: &str, cx: &mut Context<Self>) -> anyhow::Result<String> {
        self.save(cx);
        let before = self.notebook.pages();
        let path = self.notebook.rename(old, new)?;
        let new = self.notebook.page_of(&path).unwrap_or_else(|| new.to_string());
        let moved = |name: &str| match name.strip_prefix(old) {
            Some(rest) if rest.is_empty() || rest.starts_with(':') => Some(format!("{new}{rest}")),
            _ => None,
        };
        self.unfolded = self.unfolded.drain().map(|name| moved(&name).unwrap_or(name)).collect();
        self.on_folder = self.on_folder.take().map(|name| moved(&name).unwrap_or(name));
        for pin in &mut self.pinned {
            if let Some(name) = moved(pin) {
                *pin = name;
            }
        }
        if let Some(open) = &mut self.open
            && let Some(name) = open.name.as_deref().and_then(moved)
        {
            open.editor.update(cx, |editor, _| editor.set_page(name.clone()));
            open.name = Some(name);
        }
        let links = self.notebook.follow_rename(old, &new, &before);
        self.save_state();
        self.refresh(cx);
        self.follow_disk(cx);
        links?;
        Ok(new)
    }

    fn follow_link(&mut self, target: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_page(cx);
        let page = self.page().unwrap_or_default().to_string();
        let names = self.notebook.pages();
        match zim_markup::resolve(&page, target, &names) {
            LinkTarget::Page(name) => match notebook::clean_name(&name) {
                Ok(name) => self.open_page(&name, Vec::new(), true, window, cx),
                Err(error) => self.failed(format!("{error:#}"), cx),
            },
            LinkTarget::Url(url) => crate::editor_view::open_in_browser(&url),
            LinkTarget::File(file) => {
                // `src/tabs.rs:103` opens in Code, at the line.
                let line = file.rsplit_once(':').and_then(|(file, line)| Some((file, line.parse::<usize>().ok()?)));
                match line {
                    Some((file, line)) => {
                        let path = self.notebook.image_path(&page, file);
                        if path.is_file() {
                            cx.emit(NotesEvent::OpenFile(path, line.saturating_sub(1)));
                        } else {
                            self.failed(format!("{file} isn't there any more"), cx);
                        }
                    }
                    None => crate::editor_view::open_in_browser(&self.notebook.image_path(&page, &file).to_string_lossy()),
                }
            }
        }
    }

    /// A picture was pasted: saved beside the page, and put in it on a line
    /// of its own, as Zim does.
    fn paste_image(&mut self, image: &gpui::Image, cx: &mut Context<Self>) {
        self.finish_page(cx);
        let Some(page) = self.page().map(str::to_string) else {
            return self.failed("Give the note a title first".into(), cx);
        };
        match self.notebook.save_image(&page, &image.bytes, image.format.extension()) {
            Ok(link) => {
                if let Some(open) = &self.open {
                    open.editor.update(cx, |editor, cx| editor.edit(cx, |text| text.insert_line(&link)));
                }
                self.save(cx);
            }
            Err(error) => self.failed(format!("Could not paste the picture: {error:#}"), cx),
        }
    }

    /// Shows line `line` of the open page's file.
    pub fn go_to_line(&mut self, line: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(open) = &self.open {
            open.editor.update(cx, |editor, cx| editor.go_to_line(line, cx));
            self.focus_page(window, cx);
        }
    }

    // ----- Adding to a page that may not be open ----------------------------------------------

    /// Adds `text` at the end of page `name` (made if it's new). Returns
    /// its name.
    pub fn append(&mut self, name: &str, text: &str, cx: &mut Context<Self>) -> anyhow::Result<String> {
        let name = notebook::clean_name(name)?;
        self.save(cx);
        self.change_file(&name, |page| page.add_text(text))?;
        self.refresh(cx);
        self.follow_disk(cx);
        cx.notify();
        Ok(name)
    }

    /// Adds things to do to the note "To do", made (and pinned) if there's
    /// none.
    pub fn add_to_do(&mut self, boxes: &[(bool, String)], cx: &mut Context<Self>) -> anyhow::Result<()> {
        self.save(cx);
        let path = self.notebook.path_of(TODO);
        if !path.exists() && !self.pinned.iter().any(|pin| pin == TODO) {
            self.pinned.push(TODO.into());
            self.save_state();
        }
        self.change_file(TODO, |page| page.add_boxes(boxes))?;
        self.refresh(cx);
        self.follow_disk(cx);
        cx.notify();
        Ok(())
    }

    fn change_file(&self, name: &str, change: impl FnOnce(&mut PageText)) -> anyhow::Result<()> {
        let path = self.notebook.create(name)?;
        let mut page = PageText::new(&std::fs::read_to_string(&path)?);
        change(&mut page);
        std::fs::write(&path, page.text())?;
        Ok(())
    }

    pub(super) fn focus_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(open) = &self.open {
            window.focus(&open.editor.focus_handle(cx), cx);
            self.page_focused = true;
            self.before_search = None;
            self.on_folder = None;
            cx.notify();
        }
    }

    pub(super) fn failed(&mut self, what: String, cx: &mut Context<Self>) {
        cx.emit(NotesEvent::Toast(Toast::failed(what)));
    }
}

/// `leaf` beside page `name`: under the same page.
pub(super) fn beside(name: &str, leaf: &str) -> String {
    parent(name).map_or_else(|| leaf.to_string(), |parent| format!("{parent}:{leaf}"))
}
