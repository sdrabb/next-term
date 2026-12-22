//! The notebook as it is on disk: its folders, and the notes in them.
//!
//! In Zim a folder is what's under a page, so a folder may be a note too:
//! a click on its name opens that note, one on its arrow unfolds it. The
//! note that's open is always shown in its place, and Ctrl+N makes the new
//! one beside it. A note, or a folder, dragged onto another folder moves
//! there (onto a note: beside it; onto the empty space below: to the top),
//! and links follow.

use std::collections::{BTreeMap, HashSet};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Context, FontWeight, Hsla, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    ParentElement as _, Pixels, Point, Render, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};

use super::{FOLDER_ROW_HEIGHT, NotesEvent, NotesView, PageCommand, PageOp, Row};
use crate::chrome;
use crate::context_menu::MenuEntry;
use crate::icons::Icon;
use crate::notebook::{Note, leaf, parent};
use crate::toast::Toast;

/// How far a folder's notes are from it.
const INDENT: f32 = 18.0;
/// The menu of a folder lists this many of its notes.
const MENU_NOTES: usize = 15;

/// A note or a folder being dragged, by its name.
#[derive(Clone)]
pub(super) struct Dragged(String);

/// What's shown at the mouse meanwhile, and where in its row it was taken.
struct DragLabel(String, Point<Pixels>);

impl Render for DragLabel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        // Below the mouse, so that the folder under it can be read. (It's
        // drawn as far from the mouse as the row was.)
        div().pl(self.1.x + px(14.0)).pt(self.1.y + px(18.0)).child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .h(px(30.0))
                .px_3()
                .rounded(px(8.0))
                .bg(chrome::window_background())
                .border_1()
                .border_color(chrome::accent())
                .shadow_lg()
                .text_sm()
                .text_color(chrome::text())
                .child(self.0.clone()),
        )
    }
}

/// The rows of the notebook's folders. `unfolded`: the folders whose notes
/// show; `draft`: the folder of a new note that has no file yet.
pub(super) fn tree(notes: &[Note], pinned: &[String], unfolded: &HashSet<String>, draft: Option<Option<&str>>) -> Vec<Row> {
    let places: BTreeMap<&str, usize> = notes.iter().enumerate().map(|(index, note)| (note.name.as_str(), index)).collect();
    // What's in each folder ("" is the notebook), and how many notes.
    let mut inside: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    let mut seen: HashSet<&str> = HashSet::new();
    for note in notes {
        let mut name = note.name.as_str();
        while seen.insert(name) {
            let folder = parent(name);
            inside.entry(folder.unwrap_or_default()).or_default().push(name);
            match folder {
                Some(folder) => name = folder,
                None => break,
            }
        }
        let mut name = note.name.as_str();
        while let Some(folder) = parent(name) {
            *counts.entry(folder).or_default() += 1;
            name = folder;
        }
    }
    // Pinned ones, then folders, then notes, each by name.
    for (_, names) in inside.iter_mut() {
        names.sort_by_cached_key(|name| {
            let pin = pinned.iter().position(|pin| pin == name).unwrap_or(usize::MAX);
            (pin, !counts.contains_key(name), name.to_lowercase())
        });
    }
    let mut rows = Vec::new();
    // What's left to show, the next last.
    let mut left = Vec::new();
    let push = |left: &mut Vec<_>, folder: &str, depth: usize| {
        if draft.is_some_and(|under| under.unwrap_or_default() == folder) {
            left.push((None, depth));
        }
        let names = inside.get(folder).into_iter().flatten().rev();
        left.extend(names.map(|name| (Some(*name), depth)));
    };
    push(&mut left, "", 0);
    while let Some((name, depth)) = left.pop() {
        let Some(name) = name else {
            rows.push(Row::Draft(depth));
            continue;
        };
        let note = places.get(name).copied();
        let draft_in = draft == Some(Some(name));
        match (counts.get(name), note) {
            (None, Some(note)) if !draft_in => rows.push(Row::Leaf(note, depth)),
            (count, note) => {
                let open = unfolded.contains(name);
                rows.push(Row::Folder { name: name.to_string(), depth, count: count.copied().unwrap_or(0), note, open });
                if open {
                    push(&mut left, name, depth + 1);
                }
            }
        }
    }
    rows
}

/// `Work:Board` as it's written above a note: "Work / Board".
pub(super) fn path_text(folder: &str) -> String {
    folder.replace(':', " / ")
}

impl NotesView {
    /// Recent, or folders. While finding, it ends that.
    pub fn show_folders(&mut self, folders: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.query.text().is_empty() {
            // The note found stays open.
            self.clear_search();
        }
        self.folders = folders;
        self.on_folder = None;
        self.unfold_to_open();
        self.make_rows();
        self.save_state();
        if !self.page_focused {
            self.focus_box(window, cx);
        }
        self.scroll_to_open();
        cx.notify();
    }

    pub fn toggle_folders(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_folders(!self.folders, window, cx);
    }

    /// Unfolds the folders the open note is in.
    pub(super) fn unfold_to_open(&mut self) {
        let folder = match &self.open {
            Some(open) => match &open.name {
                Some(name) => parent(name).map(str::to_string),
                None => open.under.clone(),
            },
            None => None,
        };
        if let Some(folder) = folder {
            self.unfold(&folder);
        }
    }

    /// Unfolds `folder`, and those it's in.
    pub(super) fn unfold(&mut self, folder: &str) {
        let mut folder = Some(folder);
        while let Some(name) = folder {
            self.unfolded.insert(name.to_string());
            folder = parent(name);
        }
    }

    pub(super) fn fold(&mut self, folder: &str, open: bool, cx: &mut Context<Self>) {
        if open {
            self.unfolded.insert(folder.to_string());
        } else {
            self.unfolded.remove(folder);
        }
        self.make_rows();
        self.save_state();
        cx.notify();
    }

    /// The folder you're in: a new note goes there.
    pub(super) fn current_folder(&self) -> Option<String> {
        if !self.folders {
            return None;
        }
        if let Some(folder) = &self.on_folder {
            return Some(folder.clone());
        }
        let page = self.page()?;
        let is_folder = self.rows.iter().any(|row| matches!(row, Row::Folder { name, .. } if name == page));
        if is_folder { Some(page.to_string()) } else { parent(page).map(str::to_string) }
    }

    /// ← and → in the box, with nothing typed: folds, or goes to the folder;
    /// unfolds. `false`: not for the folders.
    pub(super) fn fold_key(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.folders || !self.query.text().is_empty() {
            return false;
        }
        let Some(index) = self.chosen() else { return true };
        match &self.rows[index] {
            Row::Folder { name, open: is_open, .. } if *is_open != open => {
                let name = name.clone();
                self.fold(&name, open, cx);
            }
            Row::Folder { .. } | Row::Leaf(..) if !open => {
                let folder = self.row_name(&self.rows[index]).and_then(parent).map(str::to_string);
                let row = folder.and_then(|folder| self.rows.iter().position(|row| self.row_name(row) == Some(folder.as_str())));
                if let Some(row) = row {
                    self.start_search();
                    self.choose(row, window, cx);
                }
            }
            _ => {}
        }
        true
    }

    /// `name` was dropped on `folder` (`None`: the top of the notebook).
    fn dropped(&mut self, name: &str, folder: Option<&str>, cx: &mut Context<Self>) {
        // Its title may have changed since the drag began.
        if self.page() == Some(name) {
            self.finish_page(cx);
        }
        let name = if self.notebook.path_of(name).exists() || self.notebook.attachments(name).is_dir() {
            name.to_string()
        } else {
            self.page().unwrap_or(name).to_string()
        };
        if !can_move(&name, folder) {
            return;
        }
        let new = folder.map_or_else(|| leaf(&name).to_string(), |folder| format!("{folder}:{}", leaf(&name)));
        match self.rename_page(&name, &new, cx) {
            Ok(new) => {
                if let Some(folder) = parent(&new) {
                    self.unfold(folder);
                    self.make_rows();
                }
                let place = folder.map_or("the top of the notebook".to_string(), |folder| format!("“{}”", path_text(folder)));
                cx.emit(NotesEvent::Toast(Toast::done(format!("Moved “{}” to {place}", leaf(&new)))));
            }
            Err(error) => self.failed(format!("Could not move “{}”: {error:#}", leaf(&name)), cx),
        }
    }

    /// What's at the top of a folder's menu: its notes. Then what can be
    /// done there.
    pub fn folder_menu(&self, folder: &str) -> Vec<MenuEntry> {
        let command = |op: PageOp, page: &str| PageCommand { op, page: page.to_string() };
        let mut names: Vec<&str> =
            self.notes.iter().map(|note| note.name.as_str()).filter(|name| parent(name) == Some(folder)).collect();
        names.sort_by_key(|name| name.to_lowercase());
        let mut entries: Vec<MenuEntry> = names
            .iter()
            .take(MENU_NOTES)
            .map(|name| {
                let here = if self.page() == Some(*name) { "✓ " } else { "    " };
                MenuEntry::item(format!("{here}{}", leaf(name)), "", command(PageOp::Open, name))
            })
            .collect();
        entries.push(MenuEntry::Separator);
        entries.push(MenuEntry::item(format!("New note in {}", leaf(folder)), "", command(PageOp::NewIn, folder)));
        let more = names.len().saturating_sub(MENU_NOTES);
        let show = if more > 0 { format!("Show in Folders ({more} more)") } else { "Show in Folders".to_string() };
        entries.push(MenuEntry::item(show, "", command(PageOp::Show, folder)));
        entries
    }

    /// Recent | Folders, under the box.
    pub(super) fn render_switch(&self, cx: &mut Context<Self>) -> AnyElement {
        let finding = !self.query.text().trim().is_empty();
        let half = |id: &'static str, label: &'static str, folders: bool, cx: &mut Context<Self>| {
            let on = self.folders == folders && !finding;
            div()
                .id(id)
                .flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .justify_center()
                .h(px(26.0))
                .rounded(px(6.0))
                .cursor_pointer()
                .text_color(if on { chrome::text() } else { chrome::hint_text() })
                .when(on, |half| half.bg(chrome::divider()))
                .when(!on, |half| half.hover(|half| half.text_color(chrome::text())))
                .child(label)
                .on_click(cx.listener(move |this, _, window, cx| this.show_folders(folders, window, cx)))
        };
        div()
            .flex()
            .flex_shrink_0()
            .gap_0p5()
            .mx_2()
            .my_1()
            .p_0p5()
            .rounded(px(8.0))
            .bg(chrome::window_background())
            .child(half("notes-recent", "Recent", false, cx))
            .child(half("notes-folders", "Folders", true, cx))
            .into_any_element()
    }

    /// The path above the note: a click on a folder lists what's in it.
    pub(super) fn render_path(&self, folder: Option<&str>, cx: &mut Context<Self>) -> AnyElement {
        let folder = folder.unwrap_or_default();
        let ends = folder.match_indices(':').map(|(at, _)| at).chain((!folder.is_empty()).then_some(folder.len()));
        let mut path = div().flex().flex_1().min_w_0().items_center().overflow_hidden();
        for (index, end) in ends.enumerate() {
            let name = folder[..end].to_string();
            if index > 0 {
                path = path.child(div().flex_shrink_0().child("/"));
            }
            path = path.child(
                div()
                    .id(("notes-path", index))
                    .min_w_0()
                    .truncate()
                    .px_1p5()
                    .py_0p5()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(|part| part.bg(chrome::divider()))
                    .child(leaf(&name).to_string())
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |_, event: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            cx.emit(NotesEvent::FolderMenu(event.position, name.clone()));
                        }),
                    ),
            );
        }
        path.into_any_element()
    }

    /// A folder, a note in one, or the new note.
    pub(super) fn render_tree_row(&self, index: usize, row: &Row, chosen: bool, cx: &mut Context<Self>) -> AnyElement {
        let (depth, folder) = match row {
            Row::Folder { depth, name, count, open, .. } => (*depth, Some((name.clone(), *count, *open))),
            Row::Leaf(_, depth) | Row::Draft(depth) => (*depth, None),
            _ => return div().into_any_element(),
        };
        let is_draft = matches!(row, Row::Draft(_));
        let name = self.row_name(row).unwrap_or_default().to_string();
        let label = match (&self.open, is_draft) {
            (Some(open), true) => open.editor.read(cx).text().title().filter(|title| !title.is_empty()).unwrap_or("New note").to_string(),
            _ => leaf(&name).to_string(),
        };
        let (pressed, menu) = (name.clone(), name.clone());
        // What's dropped here goes into the folder, or beside the note: in
        // a long list that's the way to the top of the notebook.
        let into = match (&folder, &self.open) {
            (Some((name, ..)), _) => Some(name.clone()),
            (None, Some(open)) if is_draft => open.under.clone(),
            _ => parent(&name).map(str::to_string),
        };
        let can_go = into.clone();
        let arrow = div().flex().flex_shrink_0().items_center().justify_center().w(px(18.0)).h_full();
        let arrow = match folder.clone() {
            Some((name, _, open)) => arrow
                .id(("notes-fold", index))
                .child((if open { Icon::ChevronDown } else { Icon::ChevronRight }).draw_sized(chrome::hint_text(), 11.0))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.fold(&name, !open, cx);
                }))
                .into_any_element(),
            None => arrow.into_any_element(),
        };
        let icon = if folder.is_some() { Icon::Folder } else { Icon::Notes };
        let color = if is_draft { chrome::accent() } else { chrome::hint_text() };
        let bright = chosen || folder.is_some();
        div()
            .id(("notes-row", index))
            .flex()
            .flex_shrink_0()
            .items_center()
            .h(px(FOLDER_ROW_HEIGHT))
            .pl(px(INDENT * depth as f32))
            .pr_2p5()
            .rounded(px(6.0))
            // As wide as its border while something is dragged over it.
            .border_1()
            .border_color(gpui::transparent_black())
            .cursor_pointer()
            .when(chosen, |row| row.bg(chrome::divider()))
            .hover(|row| row.bg(Hsla::from(chrome::divider()).opacity(0.6)))
            .child(arrow)
            .child(div().flex_shrink_0().mr_2().child(icon.draw_sized(color, 13.0)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(if bright { chrome::text() } else { chrome::bar_text() })
                    .when(chosen, |label| label.font_weight(FontWeight::MEDIUM))
                    .child(label.clone()),
            )
            .when(self.pinned.contains(&name), |row| row.child(Icon::Pin.draw_sized(chrome::hint_text(), 12.0)))
            .when_some(folder.clone(), |row, (_, count, _)| {
                row.child(div().flex_shrink_0().ml_2().text_xs().text_color(chrome::hint_text()).child(count.to_string()))
            })
            .can_drop(move |dragged, _, _| {
                dragged.downcast_ref::<Dragged>().is_some_and(|dragged| can_move(&dragged.0, can_go.as_deref()))
            })
            .drag_over::<Dragged>(|style, _, _, _| style.border_color(chrome::accent()))
            .on_drop(cx.listener(move |this, dragged: &Dragged, _, cx| {
                cx.stop_propagation();
                this.dropped(&dragged.0, into.as_deref(), cx);
            }))
            .when(!is_draft, |row| {
                row.on_drag(Dragged(name), move |_, taken, _, cx| cx.new(|_| DragLabel(label.clone(), taken)))
                    .on_click(cx.listener(move |this, _, window, cx| this.press(&pressed, window, cx)))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            if this.notes.iter().any(|note| note.name == menu) {
                                this.open_page(&menu, Vec::new(), false, window, cx);
                            }
                            cx.emit(NotesEvent::PageMenu(event.position, menu.clone()));
                        }),
                    )
            })
            .into_any_element()
    }

    /// A click on a note, or on a folder's name: opens it, or if it's only
    /// a folder, unfolds it.
    fn press(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.notes.iter().any(|note| note.name == name) {
            self.unfolded.extend(self.is_folder(name).then(|| name.to_string()));
            self.open_page(name, Vec::new(), true, window, cx);
        } else {
            let open = self.unfolded.contains(name);
            self.on_folder = Some(name.to_string());
            self.fold(name, !open, cx);
            self.focus_box(window, cx);
        }
    }

    fn is_folder(&self, name: &str) -> bool {
        self.rows.iter().any(|row| matches!(row, Row::Folder { name: folder, .. } if folder == name))
    }

    /// The space under the folders takes what's dragged there to the top.
    pub(super) fn render_top_drop(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("notes-to-top")
            .flex_1()
            .min_h(px(40.0))
            .rounded(px(6.0))
            .border_1()
            .border_color(gpui::transparent_black())
            .can_drop(|dragged, _, _| dragged.downcast_ref::<Dragged>().is_some_and(|dragged| can_move(&dragged.0, None)))
            .drag_over::<Dragged>(|style, _, _, _| style.border_color(chrome::accent()))
            .on_drop(cx.listener(|this, dragged: &Dragged, _, cx| this.dropped(&dragged.0, None, cx)))
            .into_any_element()
    }
}

/// Whether `name` can go to `folder`: not where it is, nor inside itself.
fn can_move(name: &str, folder: Option<&str>) -> bool {
    let inside = folder.is_some_and(|folder| folder == name || folder.strip_prefix(name).is_some_and(|rest| rest.starts_with(':')));
    parent(name) != folder && !inside
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(names: &[&str], pinned: &[&str], unfolded: &[&str], draft: Option<Option<&str>>) -> Vec<String> {
        let notes: Vec<Note> = names.iter().map(|name| Note::for_test(name)).collect();
        let own = |names: &[&str]| names.iter().map(|name| name.to_string()).collect::<Vec<_>>();
        tree(&notes, &own(pinned), &own(unfolded).into_iter().collect(), draft)
            .into_iter()
            .map(|row| match row {
                Row::Folder { name, depth, count, note, open } => {
                    let (sign, page) = (if open { "v" } else { ">" }, if note.is_some() { "*" } else { "" });
                    format!("{}{sign} {}{page} {count}", "  ".repeat(depth), leaf(&name))
                }
                Row::Leaf(note, depth) => format!("{}{}", "  ".repeat(depth), leaf(&notes[note].name)),
                Row::Draft(depth) => format!("{}new", "  ".repeat(depth)),
                _ => unreachable!(),
            })
            .collect()
    }

    #[test]
    fn folders_then_notes_by_name() {
        let names = ["Ideas", "Work:Board:Usb", "Work", "To do", "Work:git", "Home:Car:Tax", "Work:Board:Fuses"];
        assert_eq!(rows(&names, &["To do"], &[], None), ["To do", "> Home 1", "> Work* 3", "Ideas"]);
        assert_eq!(
            rows(&names, &["To do"], &["Work", "Work:Board"], None),
            ["To do", "> Home 1", "v Work* 3", "  v Board 2", "    Fuses", "    Usb", "  git", "Ideas"]
        );
        assert!(rows(&[], &[], &[], None).is_empty());
    }

    #[test]
    fn a_new_note_is_last_in_its_folder() {
        assert_eq!(rows(&["A:B", "C"], &[], &["A"], Some(Some("A"))), ["v A 1", "  B", "  new", "C"]);
        assert_eq!(rows(&["A:B", "C"], &[], &[], Some(None)), ["> A 1", "C", "new"]);
        // In a note that had none under it.
        assert_eq!(rows(&["C"], &[], &["C"], Some(Some("C"))), ["v C* 0", "  new"]);
    }

    #[test]
    fn where_things_can_move() {
        assert!(can_move("A:B", Some("C")) && can_move("A:B", None) && can_move("AB", Some("A")));
        assert!(!can_move("A:B", Some("A")) && !can_move("A", None));
        assert!(!can_move("A", Some("A")) && !can_move("A", Some("A:B")));
    }
}
