//! A popup that lists things to jump to, filtered as you type (like
//! Spacemacs' Helm/Ivy or VS Code's quick open).
//!
//! One view serves every list; only where the items come from differs
//! ([`PickerKind`]):
//! - **Files** (`SPC p f`): every file in the project, fuzzy-matched;
//! - **Buffers** (`SPC b b`): the open files, fuzzy-matched;
//! - **Lines** (`SPC s s`): lines of the current file matching a search;
//! - **Search** (`SPC /`): lines of every project file matching a search;
//! - **Themes** (`SPC T s`): the colour themes, previewed as you move;
//! - **Commands** (`SPC SPC`, `SPC ?`): every command by category, with its keys;
//! - **Folders** (`SPC p d`): every folder in the project, fuzzy-matched;
//! - **Projects** (`SPC p p`): projects used recently;
//! - **Recent files** (`SPC p r`): files of this project opened recently.
//!
//! Filtering and searching run on background threads, so the list stays
//! responsive on large projects; results of outdated queries are dropped.
//!
//! Keys: type to filter, Up/Down or Ctrl+N/Ctrl+P (also Ctrl+J/Ctrl+K) to
//! move, Enter to open, Escape to close; the query is a [`LineInput`].

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, EventEmitter, FocusHandle, Focusable, HighlightStyle,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render, ScrollStrategy,
    StatefulInteractiveElement as _, Styled as _, StyledText, Task, UniformListScrollHandle,
    Window, div, px, uniform_list,
};
use nt_project::{PathFilter, build_query, fuzzy_filter, list_files, search_project};

use crate::chrome;
use crate::line_input::{LineInput, LineKey};
use crate::syntax_theme;

/// Most files the finder lists (protects against enormous trees).
const MAX_FILES: usize = 1_000_000;
/// Most rows shown at once in the list.
const MAX_RESULTS: usize = 500;
/// Most matching lines a project search collects.
const MAX_SEARCH_MATCHES: usize = 2_000;
/// Height of one row, and how many rows the popup shows.
const ROW_HEIGHT: f32 = 26.0;
const VISIBLE_ROWS: usize = 15;

/// Which list the picker shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickerKind {
    Files,
    Buffers,
    /// The shown view's tabs (the bar's `▾`).
    Tabs,
    Lines,
    Search,
    Themes,
    Commands,
    Folders,
    Projects,
    /// The Code view's project header: recent projects and "Open folder…".
    ProjectList,
    RecentFiles,
    RecentFilesEverywhere,
    /// The notebook's pages, to add a note to (a new name makes a page).
    NotesPages,
}

impl PickerKind {
    fn title(self) -> &'static str {
        match self {
            PickerKind::Files => "Find file",
            PickerKind::Buffers => "Open files",
            PickerKind::Tabs => "Open tabs",
            PickerKind::Lines => "Search in file",
            PickerKind::Search => "Search in project",
            PickerKind::Themes => "Theme (moving previews it)",
            PickerKind::Commands => "All commands (Enter runs one)",
            PickerKind::Folders => "Find folder",
            PickerKind::Projects => "Switch project",
            PickerKind::ProjectList => "Projects (Enter switches; ✓ is the current one)",
            PickerKind::RecentFiles => "Recent files",
            PickerKind::RecentFilesEverywhere => "Recent files (all projects)",
            PickerKind::NotesPages => "Add to which note? (a new name makes one)",
        }
    }

    /// Lists are fuzzy-matched; Lines and Search are text searches.
    fn is_fuzzy(self) -> bool {
        !matches!(self, PickerKind::Lines | PickerKind::Search)
    }

    /// Whether the labels are paths (the fuzzy matcher then favours
    /// matches in file names).
    fn has_paths(self) -> bool {
        matches!(
            self,
            PickerKind::Files
                | PickerKind::Buffers
                | PickerKind::Tabs
                | PickerKind::Folders
                | PickerKind::Projects
                | PickerKind::ProjectList
                | PickerKind::RecentFiles
                | PickerKind::RecentFilesEverywhere
        )
    }
}

/// What choosing an item does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PickTarget {
    /// Open a file.
    File {
        path: PathBuf,
        /// Line and column (from 0) to put the cursor on, if any.
        position: Option<(usize, usize)>,
    },
    /// Show the tab with this pane.
    Tab(nt_workspace::PaneId),
    /// Switch to the theme with this name.
    Theme(&'static str),
    /// Run the command at this index of `leader::commands()`.
    Command(usize),
    /// Show this folder in the file tree.
    Folder(PathBuf),
    /// Make this folder the project.
    Project(PathBuf),
    /// Choose a folder with the system's chooser and make it the project.
    OpenFolder,
    /// Add the waiting note to this notebook page (made if it's new).
    NotesPage(String),
}

/// What the picker tells its owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PickerEvent {
    /// The user chose this.
    Picked(PickTarget),
    /// The highlighted item changed (themes are previewed this way).
    Previewed(PickTarget),
    /// The user closed the picker without choosing.
    Dismissed,
}

/// Something that can be listed.
#[derive(Debug, Clone)]
pub struct PickerItem {
    /// The main text (matched against the query, highlighted).
    pub label: String,
    /// Faint text shown before the label (e.g. `path:line`).
    pub detail: String,
    pub target: PickTarget,
}

/// A listed item with the char positions in its label to highlight.
#[derive(Debug, Clone)]
struct Row {
    item: PickerItem,
    highlights: Vec<usize>,
}

/// Which line of the search popup typing goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    Query,
    Include,
    Exclude,
}

/// The include / exclude boxes as last typed, so the next search starts
/// with them (as VS Code keeps them).
static LAST_PATH_FILTER: std::sync::Mutex<(String, String)> =
    std::sync::Mutex::new((String::new(), String::new()));

/// The picker popup.
pub struct Picker {
    kind: PickerKind,
    query: LineInput,
    /// For Search: "files to include" / "files to exclude" (comma-separated
    /// globs, see `nt_project::path_filter`), which one typing goes to, and
    /// a mistake in them.
    include: LineInput,
    exclude: LineInput,
    field: Field,
    filter_error: Option<String>,
    /// For fuzzy kinds: everything that can be listed.
    candidates: Arc<Vec<PickerItem>>,
    /// For Commands: each one's shortcut, if it has one.
    shortcuts: Vec<Option<String>>,
    /// For Lines: the text searched.
    text: Arc<String>,
    /// For Search: the project folder.
    root: PathBuf,
    /// What's listed now.
    rows: Vec<Row>,
    /// More matched than are listed.
    truncated: bool,
    /// Still listing files or searching.
    busy: bool,
    selected: usize,
    /// Bumped on every query change; results for older queries are dropped.
    generation: u64,
    /// Tells the running project search to stop (a newer query replaced it).
    cancel_search: Arc<AtomicBool>,
    /// Background work in progress (dropping it detaches nothing: it's
    /// cancelled through `cancel_search` or simply ignored).
    _work: Option<Task<()>>,
    focus_handle: FocusHandle,
    scroll: UniformListScrollHandle,
}

impl EventEmitter<PickerEvent> for Picker {}

impl Focusable for Picker {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Picker {
    /// Which list this is.
    pub fn kind(&self) -> PickerKind {
        self.kind
    }

    fn empty(kind: PickerKind, cx: &mut Context<Self>) -> Self {
        Self {
            kind,
            query: LineInput::default(),
            include: LineInput::new(LAST_PATH_FILTER.lock().map(|last| last.0.clone()).unwrap_or_default()),
            exclude: LineInput::new(LAST_PATH_FILTER.lock().map(|last| last.1.clone()).unwrap_or_default()),
            field: Field::Query,
            filter_error: None,
            candidates: Arc::new(Vec::new()),
            shortcuts: Vec::new(),
            text: Arc::new(String::new()),
            root: PathBuf::new(),
            rows: Vec::new(),
            truncated: false,
            busy: false,
            selected: 0,
            generation: 0,
            cancel_search: Arc::new(AtomicBool::new(false)),
            _work: None,
            focus_handle: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
        }
    }

    /// The file finder for the project in `root`.
    pub fn files(root: PathBuf, cx: &mut Context<Self>) -> Self {
        let mut picker = Self::empty(PickerKind::Files, cx);
        picker.busy = true;
        let listing = cx.background_executor().spawn({
            let root = root.clone();
            async move {
                list_files(&root, MAX_FILES)
                    .into_iter()
                    .map(|relative| PickerItem {
                        target: PickTarget::File {
                            path: root.join(&relative),
                            position: None,
                        },
                        label: relative,
                        detail: String::new(),
                    })
                    .collect::<Vec<_>>()
            }
        });
        picker._work = Some(cx.spawn(async move |this, cx| {
            let items = listing.await;
            let _ = this.update(cx, |picker, cx| {
                picker.candidates = Arc::new(items);
                picker.busy = false;
                picker.refresh(cx);
            });
        }));
        picker.root = root;
        picker
    }

    /// The folder finder for the project in `root`: every folder that
    /// holds a listed file (so ignored folders stay out, as in the file
    /// finder).
    pub fn folders(root: PathBuf, cx: &mut Context<Self>) -> Self {
        let mut picker = Self::empty(PickerKind::Folders, cx);
        picker.busy = true;
        let listing = cx.background_executor().spawn({
            let root = root.clone();
            async move {
                let mut folders = std::collections::BTreeSet::new();
                for file in list_files(&root, MAX_FILES) {
                    // Every ancestor of the file, below the root.
                    let mut folder = std::path::Path::new(&file).parent();
                    while let Some(path) = folder.filter(|path| !path.as_os_str().is_empty()) {
                        if !folders.insert(path.to_path_buf()) {
                            break; // Its ancestors are in already.
                        }
                        folder = path.parent();
                    }
                }
                folders
                    .into_iter()
                    .map(|relative| PickerItem {
                        target: PickTarget::Folder(root.join(&relative)),
                        label: format!("{}/", relative.display()),
                        detail: String::new(),
                    })
                    .collect::<Vec<_>>()
            }
        });
        picker._work = Some(cx.spawn(async move |this, cx| {
            let items = listing.await;
            let _ = this.update(cx, |picker, cx| {
                picker.candidates = Arc::new(items);
                picker.busy = false;
                picker.refresh(cx);
            });
        }));
        picker.root = root;
        picker
    }

    /// Projects used recently, most recent first.
    pub fn projects(projects: Vec<PathBuf>, cx: &mut Context<Self>) -> Self {
        let home = dirs::home_dir();
        let items = projects
            .into_iter()
            .map(|project| PickerItem {
                label: home_relative(&project, home.as_deref()),
                detail: String::new(),
                target: PickTarget::Project(project),
            })
            .collect();
        Self::items(PickerKind::Projects, items, cx)
    }

    /// The project header's list: `current` first (ticked), then the other
    /// recent projects, then "Open folder…".
    pub fn project_list(current: PathBuf, others: Vec<PathBuf>, cx: &mut Context<Self>) -> Self {
        let home = dirs::home_dir();
        let mut items: Vec<PickerItem> = std::iter::once(current)
            .chain(others)
            .enumerate()
            .map(|(index, project)| PickerItem {
                label: home_relative(&project, home.as_deref()),
                detail: if index == 0 { "✓".into() } else { " ".into() },
                target: PickTarget::Project(project),
            })
            .collect();
        items.push(PickerItem {
            label: "Open folder…".into(),
            detail: "+".into(),
            target: PickTarget::OpenFolder,
        });
        Self::items(PickerKind::ProjectList, items, cx)
    }

    /// Recently opened files of the project in `root`, most recent first.
    pub fn recent_files(root: PathBuf, files: Vec<PathBuf>, cx: &mut Context<Self>) -> Self {
        let items = files
            .into_iter()
            .map(|path| PickerItem {
                label: path
                    .strip_prefix(&root)
                    .unwrap_or(&path)
                    .display()
                    .to_string(),
                detail: String::new(),
                target: PickTarget::File {
                    path,
                    position: None,
                },
            })
            .collect();
        Self::items(PickerKind::RecentFiles, items, cx)
    }

    /// Recently opened files of every project, most recent first, shown
    /// from the home folder ("~/src/app/main.rs") so the project's folder
    /// can be typed to narrow them.
    pub fn recent_files_everywhere(files: Vec<PathBuf>, cx: &mut Context<Self>) -> Self {
        let home = dirs::home_dir();
        let items = files
            .into_iter()
            .map(|path| PickerItem {
                label: home_relative(&path, home.as_deref()),
                detail: String::new(),
                target: PickTarget::File {
                    path,
                    position: None,
                },
            })
            .collect();
        Self::items(PickerKind::RecentFilesEverywhere, items, cx)
    }

    /// A fuzzy list of fixed items (e.g. the open files).
    pub fn items(kind: PickerKind, items: Vec<PickerItem>, cx: &mut Context<Self>) -> Self {
        let mut picker = Self::empty(kind, cx);
        picker.candidates = Arc::new(items);
        picker.refresh(cx);
        picker
    }

    /// The colour themes, starting on the active one.
    pub fn themes(cx: &mut Context<Self>) -> Self {
        let items = nt_theme::THEMES
            .iter()
            .map(|theme| PickerItem {
                label: theme.label.to_string(),
                detail: if theme.name == nt_theme::current().name {
                    "● ".to_string()
                } else {
                    "  ".to_string()
                },
                target: PickTarget::Theme(theme.name),
            })
            .collect();
        Self::items(PickerKind::Themes, items, cx)
    }

    /// Every command, by category, with its shortcut and leader keys.
    pub fn commands(cx: &mut Context<Self>) -> Self {
        let commands = crate::leader::commands();
        let items = commands
            .iter()
            .enumerate()
            .map(|(index, command)| PickerItem {
                label: capitalised(command.description),
                detail: String::new(),
                target: PickTarget::Command(index),
            })
            .collect();
        let shortcuts = commands.iter().map(|command| crate::actions::shortcut((command.action)().as_ref(), cx)).collect();
        let mut picker = Self::items(PickerKind::Commands, items, cx);
        picker.shortcuts = shortcuts;
        picker
    }

    /// Search in the lines of one file.
    pub fn lines(path: PathBuf, text: String, cx: &mut Context<Self>) -> Self {
        let mut picker = Self::empty(PickerKind::Lines, cx);
        picker.root = path;
        picker.text = Arc::new(text);
        picker
    }

    /// Search in every file of the project in `root`, starting with
    /// `query` if given (the selected text) already searched.
    pub fn search(root: PathBuf, query: Option<String>, cx: &mut Context<Self>) -> Self {
        let mut picker = Self::empty(PickerKind::Search, cx);
        picker.root = root;
        if let Some(query) = query {
            // Selected text is looked for as written (no regex).
            picker.query = LineInput::new(regex_escape_simple(&query));
            picker.refresh(cx);
        }
        picker
    }

    // ----- Filtering ------------------------------------------------------------

    /// Re-runs the filter or search for the current query.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        let generation = self.generation;
        // Stop a project search for an older query.
        self.cancel_search.store(true, Ordering::Relaxed);
        self.cancel_search = Arc::new(AtomicBool::new(false));

        let query = self.query.text().to_string();
        let kind = self.kind;
        let work = match kind {
            PickerKind::Lines => {
                let text = self.text.clone();
                let path = self.root.clone();
                cx.background_executor().spawn(async move {
                    let Some(regex) = build_query(&query) else {
                        return (Vec::new(), false);
                    };
                    let mut rows = Vec::new();
                    let mut truncated = false;
                    for (line, content) in text.lines().enumerate() {
                        let ranges: Vec<_> = regex.find_iter(content).map(|m| m.range()).collect();
                        if ranges.is_empty() {
                            continue;
                        }
                        if rows.len() == MAX_RESULTS {
                            truncated = true;
                            break;
                        }
                        let column = content[..ranges[0].start].chars().count();
                        rows.push(text_row(
                            content,
                            &ranges,
                            format!("{:>5}  ", line + 1),
                            PickTarget::File {
                                path: path.clone(),
                                position: Some((line, column)),
                            },
                        ));
                    }
                    (rows, truncated)
                })
            }
            PickerKind::Search => {
                let root = self.root.clone();
                let cancel = self.cancel_search.clone();
                if let Ok(mut last) = LAST_PATH_FILTER.lock() {
                    *last = (self.include.text().to_string(), self.exclude.text().to_string());
                }
                let filter = match PathFilter::new(self.include.text(), self.exclude.text()) {
                    Ok(filter) => {
                        self.filter_error = None;
                        filter
                    }
                    Err(error) => {
                        // Keep the last results until the pattern is fixed.
                        self.filter_error = Some(error);
                        cx.notify();
                        return;
                    }
                };
                self.busy = !query.is_empty();
                cx.background_executor().spawn(async move {
                    let Some(regex) = build_query(&query) else {
                        return (Vec::new(), false);
                    };
                    let results =
                        search_project(&root, &regex, &filter, MAX_SEARCH_MATCHES, &cancel);
                    let rows = results
                        .matches
                        .iter()
                        .map(|found| {
                            let column = found.text[..found.ranges[0].start].chars().count();
                            text_row(
                                &found.text,
                                &found.ranges,
                                format!("{}:{}  ", found.path, found.line + 1),
                                PickTarget::File {
                                    path: root.join(&found.path),
                                    position: Some((found.line, column)),
                                },
                            )
                        })
                        .collect();
                    (rows, results.truncated)
                })
            }
            // Every other list is fuzzy-matched.
            _ => {
                let candidates = self.candidates.clone();
                let paths = kind.has_paths();
                cx.background_executor().spawn(async move {
                    let labels: Vec<&str> =
                        candidates.iter().map(|item| item.label.as_str()).collect();
                    let matches = fuzzy_filter(&query, &labels, MAX_RESULTS + 1, paths);
                    let truncated = matches.len() > MAX_RESULTS;
                    let mut rows: Vec<Row> = matches
                        .into_iter()
                        .take(MAX_RESULTS)
                        .map(|found| Row {
                            item: candidates[found.index].clone(),
                            highlights: found.positions,
                        })
                        .collect();
                    if kind == PickerKind::Commands {
                        group_by_category(&mut rows);
                    }
                    // Notes: a name no page has makes a new page.
                    let name = query.trim();
                    if kind == PickerKind::NotesPages
                        && !name.is_empty()
                        && !labels.iter().any(|label| label.eq_ignore_ascii_case(name))
                    {
                        rows.push(Row {
                            item: PickerItem {
                                label: name.to_string(),
                                detail: "New note: ".to_string(),
                                target: PickTarget::NotesPage(name.to_string()),
                            },
                            highlights: Vec::new(),
                        });
                    }
                    (rows, truncated)
                })
            }
        };

        self._work = Some(cx.spawn(async move |this, cx| {
            let (rows, truncated) = work.await;
            let _ = this.update(cx, |picker, cx| {
                if picker.generation != generation {
                    return; // A newer query is on its way.
                }
                picker.rows = rows;
                picker.truncated = truncated;
                picker.busy = false;
                picker.selected = 0;
                picker.scroll.scroll_to_item(0, ScrollStrategy::Top);
                cx.notify();
            });
        }));
        cx.notify();
    }

    // ----- Input ----------------------------------------------------------------

    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        let key = keystroke.key.as_str();
        if modifiers.platform && !matches!(key, "left" | "right" | "backspace") {
            return; // App shortcuts (Cmd+...) keep working.
        }
        // Search: Tab / Shift+Tab move between the query and the
        // include / exclude boxes.
        if self.kind == PickerKind::Search && key == "tab" {
            self.field = match (self.field, modifiers.shift) {
                (Field::Query, false) | (Field::Exclude, true) => Field::Include,
                (Field::Include, false) | (Field::Query, true) => Field::Exclude,
                (Field::Exclude, false) | (Field::Include, true) => Field::Query,
            };
            cx.stop_propagation();
            return cx.notify();
        }
        match (modifiers.control, key) {
            (_, "escape") | (true, "g") => cx.emit(PickerEvent::Dismissed),
            (_, "enter") => self.pick(self.selected, cx),
            (_, "down") | (true, "n") | (true, "j") => self.move_selection(1, cx),
            (_, "up") | (true, "p") | (true, "k") => self.move_selection(-1, cx),
            (_, "pagedown") => self.move_selection(VISIBLE_ROWS as isize, cx),
            (_, "pageup") => self.move_selection(-(VISIBLE_ROWS as isize), cx),
            _ => {
                let before = self.typed().text().to_string();
                if self.typed().key(keystroke) == LineKey::Ignored {
                    return;
                }
                // Only moving the cursor keeps the results as they are.
                if self.typed().text() != before {
                    self.refresh(cx);
                }
                cx.notify();
            }
        }
        cx.stop_propagation();
    }

    /// The text typing goes to.
    fn typed(&mut self) -> &mut LineInput {
        match self.field {
            Field::Query => &mut self.query,
            Field::Include => &mut self.include,
            Field::Exclude => &mut self.exclude,
        }
    }

    /// The include / exclude lines under a project search's query.
    fn render_path_filters(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let line = |field: Field, label: &'static str, input: &LineInput, placeholder: &'static str| {
            let active = self.field == field;
            div()
                .id(label)
                .flex()
                .items_center()
                .px_3()
                .h(px(24.0))
                .text_xs()
                .cursor_text()
                .when(active, |line| line.bg(chrome::divider()))
                .child(
                    div()
                        .w(px(120.0))
                        .flex_shrink_0()
                        .text_color(if active { chrome::accent() } else { chrome::hint_text() })
                        .child(label),
                )
                .child(render_input(input, active))
                .when(input.text().is_empty() && !active, |line| {
                    line.child(div().text_color(chrome::hint_text()).child(placeholder))
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.field = field;
                    cx.notify();
                }))
        };
        div()
            .flex()
            .flex_col()
            .border_b_1()
            .border_color(chrome::divider())
            .child(line(Field::Include, "files to include", &self.include, "e.g. *.rs, src/ui  (Tab)"))
            .child(line(Field::Exclude, "files to exclude", &self.exclude, "e.g. tests, *.min.js, target"))
            .when_some(self.filter_error.clone(), |list, error| {
                list.child(div().px_3().text_xs().text_color(chrome::error_text()).child(error))
            })
            .into_any_element()
    }

    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.rows.is_empty() {
            return;
        }
        let last = self.rows.len() as isize - 1;
        self.selected = (self.selected as isize + delta).clamp(0, last) as usize;
        self.scroll
            .scroll_to_item(self.selected, ScrollStrategy::Nearest);
        if self.kind == PickerKind::Themes
            && let Some(row) = self.rows.get(self.selected)
        {
            cx.emit(PickerEvent::Previewed(row.item.target.clone()));
        }
        cx.notify();
    }

    fn pick(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(row) = self.rows.get(index) {
            cx.emit(PickerEvent::Picked(row.item.target.clone()));
        }
    }

    // ----- Rendering ------------------------------------------------------------

    fn render_rows(
        &mut self,
        range: std::ops::Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        range
            .filter_map(|index| self.rows.get(index).map(|row| (index, row)))
            .map(|(index, row)| {
                let is_selected = index == self.selected;
                let label = highlighted(&row.item.label, &row.highlights);
                let command = command_of(row).map(|command| {
                    // Each category is named once, on its first row.
                    let above = index.checked_sub(1).and_then(|above| command_of(&self.rows[above]));
                    let first = above.is_none_or(|above| above.category != command.category);
                    let shortcut = match row.item.target {
                        PickTarget::Command(index) => self.shortcuts.get(index).cloned().flatten(),
                        _ => None,
                    };
                    (if first { command.category } else { "" }, shortcut, command.keys)
                });
                div()
                    .id(("picker-row", index))
                    .w_full()
                    .flex()
                    .items_center()
                    .h(px(ROW_HEIGHT))
                    .px_3()
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .when(is_selected, |row| row.bg(chrome::divider()))
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_color(chrome::hint_text())
                            .child(row.item.detail.clone()),
                    )
                    .when_some(command.as_ref().map(|command| command.0), |row, category| {
                        row.child(div().flex_shrink_0().w(px(92.0)).text_xs().text_color(chrome::hint_text()).child(category))
                    })
                    .child(div().text_color(syntax_theme::text()).child(label))
                    // The keys, each kind in a column of its own.
                    .when_some(command, |row, (_, shortcut, keys)| {
                        let column = |width: f32, text: Option<String>| {
                            div()
                                .flex()
                                .flex_shrink_0()
                                .justify_end()
                                .w(px(width))
                                .children(text.map(|text| chrome::key(text).when(is_selected, |key| key.bg(chrome::bar_background()))))
                        };
                        row.child(div().flex_1())
                            .child(column(150.0, shortcut))
                            .child(column(90.0, keys.map(|keys| format!("SPC {}", crate::leader::spaced(keys)))))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.pick(index, cx)))
                    .into_any_element()
            })
            .collect()
    }
}

impl Render for Picker {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let status = if self.busy {
            "…".to_string()
        } else if self.truncated {
            format!("{}+", self.rows.len())
        } else {
            self.rows.len().to_string()
        };
        let hint = match (self.kind.is_fuzzy(), self.query.text().is_empty()) {
            (false, true) => "type to search (regex; lowercase ignores case)",
            _ => "",
        };

        div()
            .occlude()
            .key_context({
                // Always typing: Ctrl+V pastes into the query.
                let mut context = gpui::KeyContext::default();
                context.add("Picker");
                context.add("TextArea");
                context
            })
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_action(cx.listener(|this, _: &crate::actions::Paste, _, cx| {
                if let Some(line) = crate::line_input::clipboard_line(cx) {
                    this.typed().insert(&line);
                    this.refresh(cx);
                }
            }))
            // Middle click: the text selected last.
            .on_mouse_down(
                gpui::MouseButton::Middle,
                cx.listener(|this, _, _, cx| {
                    if let Some(line) = crate::primary::get(cx).and_then(|text| crate::line_input::one_line(&text)) {
                        this.typed().insert(&line);
                        this.refresh(cx);
                    }
                    cx.stop_propagation();
                }),
            )
            .flex()
            .flex_col()
            .w(px(760.0))
            .max_w_full()
            .bg(chrome::bar_background())
            .border_1()
            .border_color(chrome::divider())
            .rounded(chrome::PANE_RADIUS)
            .shadow_lg()
            .overflow_hidden()
            .text_sm()
            // Header: title and count.
            .child(
                div()
                    .flex()
                    .px_3()
                    .py_1()
                    .text_xs()
                    .text_color(chrome::hint_text())
                    .child(div().flex_1().child(self.kind.title()))
                    .child(status),
            )
            // The query, with its cursor.
            .child(
                div()
                    .flex()
                    .items_center()
                    .px_3()
                    .h(px(34.0))
                    .border_b_1()
                    .border_color(chrome::divider())
                    .text_color(syntax_theme::text())
                    .child(div().text_color(chrome::accent()).child("› "))
                    .child(render_input(&self.query, self.field == Field::Query))
                    .child(div().pl_3().text_color(chrome::hint_text()).child(hint)),
            )
            .when(self.kind == PickerKind::Search, |picker| {
                picker.child(self.render_path_filters(cx))
            })
            .child(
                uniform_list(
                    "picker-rows",
                    self.rows.len(),
                    cx.processor(Self::render_rows),
                )
                .track_scroll(&self.scroll)
                .h(px(ROW_HEIGHT * VISIBLE_ROWS as f32)),
            )
    }
}

/// What's typed in one of the popup's lines, with the cursor if typing goes
/// there.
fn render_input(input: &LineInput, active: bool) -> AnyElement {
    if active {
        input.render(syntax_theme::text()).into_any_element()
    } else {
        div().text_color(syntax_theme::text()).child(input.text().to_string()).into_any_element()
    }
}

/// A row for a matching line: leading indentation removed (so results
/// line up), match ranges turned into char positions for highlighting.
fn text_row(
    content: &str,
    ranges: &[std::ops::Range<usize>],
    detail: String,
    target: PickTarget,
) -> Row {
    let trimmed = content.trim_start();
    let offset = content.len() - trimmed.len();
    let mut highlights = Vec::new();
    for range in ranges {
        let start = range.start.saturating_sub(offset);
        let end = range.end.saturating_sub(offset);
        let first_char = trimmed[..start.min(trimmed.len())].chars().count();
        let count = trimmed[start.min(trimmed.len())..end.min(trimmed.len())]
            .chars()
            .count();
        highlights.extend(first_char..first_char + count);
    }
    Row {
        item: PickerItem {
            label: trimmed.to_string(),
            detail,
            target,
        },
        highlights,
    }
}

/// `text` with the chars at `positions` drawn in the accent colour.
fn highlighted(text: &str, positions: &[usize]) -> StyledText {
    let style = HighlightStyle {
        color: Some(chrome::accent().into()),
        ..HighlightStyle::default()
    };
    let mut ranges = Vec::new();
    let mut wanted = positions.iter().peekable();
    for (char_index, (byte, ch)) in text.char_indices().enumerate() {
        while wanted.next_if(|&&p| p < char_index).is_some() {}
        if wanted.next_if(|&&p| p == char_index).is_some() {
            ranges.push((byte..byte + ch.len_utf8(), style));
        }
    }
    StyledText::new(text.to_string()).with_highlights(ranges)
}

/// The command a row runs, in the palette.
fn command_of(row: &Row) -> Option<&'static crate::leader::Command> {
    match row.item.target {
        PickTarget::Command(index) => crate::leader::commands().get(index),
        _ => None,
    }
}

/// Puts the commands of a category together: the category of the best match
/// first, and in each the best match first.
fn group_by_category(rows: &mut [Row]) {
    let mut order: Vec<&str> = Vec::new();
    for command in rows.iter().filter_map(command_of) {
        if !order.contains(&command.category) {
            order.push(command.category);
        }
    }
    rows.sort_by_key(|row| command_of(row).and_then(|command| order.iter().position(|name| *name == command.category)));
}

/// "split right" -> "Split right".
fn capitalised(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect())
}

/// `path` from the home folder: "~/src/app" reads better than
/// "/home/me/src/app".
fn home_relative(path: &std::path::Path, home: Option<&std::path::Path>) -> String {
    match home.and_then(|home| path.strip_prefix(home).ok()) {
        Some(relative) => format!("~/{}", relative.display()),
        None => path.display().to_string(),
    }
}

/// `text` with regular expression characters escaped, so the search finds
/// it as written (the query is a regex).
fn regex_escape_simple(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for c in text.chars() {
        if "\\.+*?()|[]{}^$#&-~".contains(c) {
            escaped.push('\\');
        }
        escaped.push(c);
    }
    escaped
}

#[cfg(test)]
mod selection_search_tests {
    use super::*;

    #[test]
    fn selected_text_is_found_as_written() {
        for text in ["a.b(c)", "x+y*[z]", "fn main() {", "#[derive", "a-b ~c &d"] {
            let regex = build_query(&regex_escape_simple(text)).unwrap();
            assert!(regex.is_match(&format!("before {text} after")), "{text}");
            assert!(!regex.is_match("something else"), "{text}");
        }
        // "." is not "any char".
        let regex = build_query(&regex_escape_simple("a.b")).unwrap();
        assert!(!regex.is_match("axb"));
    }
}
