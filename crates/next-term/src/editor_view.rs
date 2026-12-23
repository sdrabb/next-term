//! A pane for editing a file: Vim-style or VS Code-style editing, syntax
//! highlighting, git change markers and an inline diff view.
//!
//! This view is the glue between `nt_editor` (editing rules), `nt_syntax`
//! (highlighting) and the screen:
//! - **Loading**: the file and its last committed version (`git show
//!   HEAD:<file>`) are read on a background thread.
//! - **Changes on disk** by other programs are taken in (see `disk.rs`).
//! - **Keys** are translated into `nt_editor::KeyPress`es; the editor does
//!   the rest. (`Space` in Normal mode starts a Spacemacs-style leader
//!   sequence; the workspace handles those, see `leader.rs`. This view
//!   tells it when Space is free through its key context, `vim_normal`.)
//! - **Keymap**: Vim (modal) or VS Code (always typing, Shift selects).
//!   The key context gets `vscode` in VS Code mode, which enables VS
//!   Code's shortcuts (actions.rs); this view runs them on the editor.
//! - **Mouse**: click places the cursor, drag selects, double-click selects
//!   a word, triple-click a line, Shift+click extends; right-click asks the
//!   workspace for the editor menu.
//! - **Highlighting** and **git markers** are recomputed on a background
//!   thread after each change, so typing never waits for them.
//! - **Drawing** builds only the visible lines (`uniform_list`), so huge
//!   files stay smooth.
//! - **Diff view** (`SPC g d` or Ctrl+Shift+D): the whole file as a unified
//!   diff against the last commit, removed lines in red, added in green.
//! - **Blame** (`SPC g b`): who wrote each line, beside it (see `blame.rs`).
//! - **Analyze mode** (`SPC t a` or Ctrl+Shift+A): the file read-only,
//!   narrowed by `grep` commands (see `analyze.rs`).

mod ask;
pub use ask::ask_card;
mod blame;
pub use blame::LineOrigin;
mod change;
mod disk;
mod rows;

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, ClipboardItem, Context, EventEmitter, FocusHandle, Focusable, HighlightStyle,
    InteractiveElement as _, IntoElement, KeyContext, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, ParentElement as _, Pixels, Point, Render, Rgba, ScrollStrategy,
    StatefulInteractiveElement as _, Styled as _, StyledText, Task, UniformListScrollHandle,
    Window, canvas, div, point, px, uniform_list,
};
use nt_editor::{
    Buffer, DiffRow, DiffRowKind, Editor, EditorEvent, Key, KeyPress, Keymap, LineChanges,
    LineStatus, Mode, Position, diff_rows, git_head_text,
};
use nt_syntax::{LanguageSpec, LineSpan, SyntaxSet, spans_by_line};

use crate::line_input::{LineInput, LineKey, render_line};
use crate::workspace::Excerpt;
use crate::actions::{
    Copy, CopyFilePath, CopyRelativeFilePath, CopyRemoteLink, Cut, OpenOnRemote, ToggleAnalyze, DeleteLine, FindInFile, InsertDateTime, FindNext, FindPrevious, GoToLine, Paste, Redo,
    Save, SelectAll, SelectLine, ToggleComment, ToggleDiff, ToggleKeymap, ToggleLineNumbers,
    ToggleWhitespace, Undo,
};
use crate::analyze::{self, Row};
use crate::chrome;
use crate::editor_line::{DisplayLine, layout_line};
use crate::font::{CellMetrics, FontSettings};
use crate::syntax_theme;

/// What an editor pane asks its owner (the workspace) to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditorViewEvent {
    /// The user clicked into this pane.
    Focused,
    /// The title changed (e.g. the "modified" mark appeared).
    TitleChanged,
    /// Close this pane (`:q`, `:wq`, ...).
    Close,
    /// Right-click at this window position, on this line of the text (if on
    /// one): show the editor menu.
    ContextMenu(Point<Pixels>, Option<usize>),
    /// Show the commit that wrote a line in the History view.
    ShowLineChange(LineOrigin),
    /// Something happened to the file (saved, copied, ...): say so.
    Notify(crate::toast::Toast),
    /// Paste with a picture (and no text) on the clipboard: the owner
    /// may keep it (the notes do, as Zim).
    PasteImage(gpui::Image),
    /// Ask an AI agent this about these lines (see `ask.rs`).
    Ask { excerpt: Excerpt, question: String },
}

/// Analyze mode's state (see `analyze.rs`).
struct AnalyzeView {
    /// The grep arguments applied, in order (each narrows the previous).
    filters: Vec<String>,
    /// The file's rows, then the rows after each filter: `stages[i + 1]`
    /// is the result of `filters[i]`. Undoing a filter just drops one.
    stages: Vec<Vec<Row>>,
    /// The highlighted row.
    selected: usize,
    /// The grep being typed, if one is.
    input: Option<LineInput>,
    /// While typing: the rows the typed grep keeps, updated as it's typed
    /// (shown instead of the last stage), and the text they're for.
    preview: Option<(String, Vec<Row>)>,
    /// While typing: why the typed grep doesn't run (yet), e.g. an
    /// unfinished regex. The last good preview stays shown.
    preview_error: Option<String>,
    /// The live grep waiting or running for the text typed.
    preview_task: Option<Task<()>>,
    /// The file line highlighted when typing started, to stay near.
    anchor_line: Option<usize>,
    /// Why the last grep failed.
    error: Option<String>,
    /// A grep running in the background.
    task: Option<Task<()>>,
    scroll: UniformListScrollHandle,
    /// The widest row shown, in columns, and which rows it was measured
    /// for (where they are and how many), for the sideways scroll.
    widest: Option<(usize, usize, usize)>,
}

impl AnalyzeView {
    /// The rows shown: the live preview while typing a grep, otherwise the
    /// result of the last filter.
    fn rows(&self) -> &[Row] {
        match &self.preview {
            Some((_, rows)) => rows,
            None => self.base_rows(),
        }
    }

    /// The result of the last filter: what the next grep reads.
    fn base_rows(&self) -> &[Row] {
        self.stages.last().map_or(&[], Vec::as_slice)
    }

    /// Stops the live preview and shows the last stage again.
    fn end_preview(&mut self) {
        self.preview = None;
        self.preview_error = None;
        self.preview_task = None;
        let line = self.anchor_line.take().or(self.selected_line());
        self.select_near(line);
    }

    /// Highlights row `index` (clamped) and scrolls to it.
    fn select(&mut self, index: usize) {
        let count = self.rows().len();
        self.selected = index.min(count.saturating_sub(1));
        self.scroll
            .scroll_to_item(self.selected, ScrollStrategy::Nearest);
    }

    /// Highlights the first row at or after file line `line` (after the
    /// rows changed, so the same place in the file stays in view).
    fn select_near(&mut self, line: Option<usize>) {
        let line = line.unwrap_or(0);
        let index = self
            .rows()
            .iter()
            .position(|row| row.line.is_some_and(|l| l >= line))
            .unwrap_or(usize::MAX);
        self.select(index);
        self.scroll
            .scroll_to_item(self.selected, ScrollStrategy::Center);
    }

    /// The file line of the highlighted row.
    fn selected_line(&self) -> Option<usize> {
        self.rows().get(self.selected).and_then(|row| row.line)
    }

    /// The filters as a pipeline, for the status line.
    fn pipeline(&self) -> String {
        self.filters
            .iter()
            .map(|filter| format!("grep {filter}"))
            .collect::<Vec<_>>()
            .join(" | ")
    }
}

/// An editor pane.
pub struct EditorView {
    /// The file shown.
    path: PathBuf,
    /// Path relative to the project, for titles.
    display_path: String,
    /// The editor, once the file is loaded.
    editor: Option<Editor>,
    /// Why the file couldn't be opened, if it couldn't.
    load_error: Option<String>,
    /// The file's language, if recognised.
    language: Option<&'static LanguageSpec>,
    /// Shared highlighting setup.
    syntax: Arc<SyntaxSet>,

    /// Highlight spans for each line, possibly a little behind the text.
    highlights: Vec<Vec<LineSpan>>,
    /// Buffer version `highlights` was computed for.
    highlighted_version: Option<u64>,
    /// Background highlighting in progress.
    highlight_task: Option<Task<()>>,

    /// The file as of the last commit, if it's in git.
    git_base: Option<Arc<String>>,
    /// Per-line git changes, for the gutter.
    line_changes: LineChanges,
    /// Buffer version `line_changes` was computed for.
    changes_version: Option<u64>,
    /// Background diffing in progress.
    changes_task: Option<Task<()>>,

    /// Who wrote each line, while that's shown.
    blame: Option<blame::BlameColumn>,
    /// Looking for the commit that wrote a line.
    _line_change: Option<Task<()>>,

    /// The diff view's rows while it's shown.
    diff_view: Option<Vec<DiffRow>>,
    /// Analyze mode, while it's on.
    analyze: Option<AnalyzeView>,
    /// Analyze mode's filters, kept while it's off to come back to them.
    analyze_filters: Vec<String>,
    /// Draw spaces and tabs as faint `·` / `→` marks.
    show_whitespace: bool,
    /// Whether the gutter shows line numbers (`SPC t n`).
    show_line_numbers: bool,
    /// Where to put the cursor once the file has loaded (when opened at a
    /// line, e.g. from a search result).
    pending_cursor: Option<Position>,
    /// A message from this view (not the editor) for the status line,
    /// cleared by the next key.
    transient_message: Option<String>,
    /// Set after a first close request with unsaved changes.
    close_warned: bool,
    /// Vim or VS Code keys (applied to the editor once loaded).
    keymap: Keymap,
    /// The left mouse button went down on the text and is still held:
    /// moving the mouse selects.
    dragging: bool,
    /// Whether the buffer was modified at the last check (to notice changes).
    was_modified: bool,

    focus_handle: FocusHandle,
    scroll: UniformListScrollHandle,
    /// Where the scrollbar's thumb was grabbed.
    scrollbar_grab: crate::scrollbar::Grab,
    /// The change opened with a click on its gutter mark (see `change.rs`).
    change: Option<change::OpenChange>,
    font: FontSettings,
    /// Top-left corner of the text area in window coordinates (written
    /// while painting, read to turn clicks into positions).
    origin: Rc<Cell<Point<Pixels>>>,
    /// Width of the text area with the gutter (written while painting).
    area_width: Rc<Cell<f32>>,
    /// The sideways scroll, for lines wider than the pane.
    hscroll: crate::scrollbar::HScroll,
    /// The list last drawn (Analyze mode's or not) and its number of rows:
    /// when they change, the scrollbar needs one more frame to measure.
    drawn_rows: (bool, usize),
    /// The widest line in display columns, and the buffer version it was
    /// measured for (in the background, with the highlighting; tabs count
    /// as one, and drawing lines corrects that).
    widest: Cell<(u64, usize)>,
    /// A character's width, from the last frame.
    cell_width: f32,
    /// How high rows really are: the font's row height in whole pixels of
    /// the screen, as GPUI lays them out.
    row_height: Pixels,
    _load_task: Task<()>,
    /// Re-reads the git version now and then (a commit, a checkout or a
    /// stash changes what the file is compared with).
    _git_watcher: Task<()>,
    /// Follows what other programs write to the file (see `disk.rs`).
    _disk_watcher: Task<()>,
    /// The file changed on disk while there were unsaved changes.
    conflict: Option<disk::Conflict>,
    /// The box to ask an AI agent about some lines, while it's open.
    ask: Option<ask::Ask>,
}

impl EventEmitter<EditorViewEvent> for EditorView {}

impl Focusable for EditorView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EditorView {
    /// An editor for `path`, which starts loading it right away.
    /// `show_whitespace` is the initial "render whitespace" setting.
    pub fn new(
        path: PathBuf,
        display_path: String,
        font: FontSettings,
        syntax: Arc<SyntaxSet>,
        show_whitespace: bool,
        keymap: Keymap,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            _load_task: Self::load(path.clone(), cx),
            _git_watcher: Self::watch_git_base(cx),
            _disk_watcher: Self::watch_disk(cx),
            conflict: None,
            ask: None,
            language: nt_syntax::detect(&path),
            path,
            display_path,
            editor: None,
            load_error: None,
            syntax,
            highlights: Vec::new(),
            highlighted_version: None,
            highlight_task: None,
            git_base: None,
            line_changes: LineChanges::default(),
            changes_version: None,
            changes_task: None,
            blame: None,
            _line_change: None,
            diff_view: None,
            analyze: None,
            analyze_filters: Vec::new(),
            show_whitespace,
            show_line_numbers: true,
            pending_cursor: None,
            transient_message: None,
            close_warned: false,
            keymap,
            dragging: false,
            was_modified: false,
            focus_handle: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
            scrollbar_grab: Default::default(),
            change: None,
            row_height: font.row_height(),
            font,
            origin: Rc::new(Cell::new(point(px(0.0), px(0.0)))),
            area_width: Rc::new(Cell::new(0.0)),
            hscroll: Default::default(),
            drawn_rows: (false, 0),
            widest: Cell::new((u64::MAX, 0)),
            cell_width: 0.0,
        }
    }

    /// The file was renamed or moved (in the file tree): follow it.
    pub fn set_path(&mut self, path: PathBuf, display_path: String, cx: &mut Context<Self>) {
        if let Some(editor) = &mut self.editor {
            editor.set_path(path.clone());
        }
        self.language = nt_syntax::detect(&path);
        self.highlighted_version = None;
        self.path = path;
        self.display_path = display_path;
        self.restart_blame(cx);
        self.refresh_background_work(cx);
        cx.emit(EditorViewEvent::TitleChanged);
        cx.notify();
    }

    /// The selected text, if on one line: what a project search starts
    /// with (Ctrl+Shift+F).
    pub fn selected_search_text(&self) -> Option<String> {
        self.editor.as_ref()?.selected_search_text()
    }

    /// The selected text, or else the cursor's line (in Analyze mode, the
    /// highlighted one), to give to an AI agent.
    pub fn excerpt(&self) -> Option<Excerpt> {
        let editor = self.editor.as_ref()?;
        let buffer = editor.buffer();
        let modified = buffer.is_modified();
        let line = match &self.analyze {
            Some(analyze) => analyze.selected_line()?,
            None => {
                if let (Some(selection), Some(text)) = (editor.selection(), editor.selected_text()) {
                    let (first, last) = (selection.start.line + 1, selection.end.line + 1);
                    return Some(Excerpt { first, last, text, modified });
                }
                editor.cursor().line
            }
        };
        Some(Excerpt { first: line + 1, last: line + 1, text: buffer.line(line), modified })
    }

    /// The file shown.
    pub fn path(&self) -> &std::path::Path {
        &self.path
    }

    /// Title for the pane's title bar: the path, plus `●` if unsaved.
    pub fn title(&self) -> String {
        if self.is_modified() {
            format!("{} ●", self.display_path)
        } else {
            self.display_path.clone()
        }
    }

    /// True if there are unsaved changes.
    pub fn is_modified(&self) -> bool {
        self.editor
            .as_ref()
            .is_some_and(|editor| editor.buffer().is_modified())
    }

    /// The cursor position (where it will be, while still loading).
    pub fn cursor(&self) -> Position {
        match &self.editor {
            Some(editor) => editor.cursor(),
            None => self.pending_cursor.unwrap_or_default(),
        }
    }

    /// The whole text, if loaded (for searching in it).
    pub fn text(&self) -> Option<String> {
        self.editor.as_ref().map(|editor| editor.buffer().to_text())
    }

    /// Moves the cursor to `position` and scrolls it to the middle of the
    /// view. If the file is still loading, this happens once it's loaded.
    pub fn go_to(&mut self, position: Position, cx: &mut Context<Self>) {
        self.leave_analyze();
        let Some(editor) = &mut self.editor else {
            self.pending_cursor = Some(position);
            return;
        };
        self.diff_view = None;
        editor.set_cursor(position);
        let line = editor.cursor().line;
        self.scroll.scroll_to_item(self.rows().row_of(line), ScrollStrategy::Center);
        cx.notify();
    }

    /// Switches between Vim and VS Code keys.
    pub fn set_keymap(&mut self, keymap: Keymap, cx: &mut Context<Self>) {
        self.keymap = keymap;
        if let Some(editor) = &mut self.editor {
            editor.set_keymap(keymap);
        }
        cx.notify();
    }

    /// The key context: `Editor`; `vscode` in VS Code mode; `vim_normal`
    /// while Space is free for leader keys (Normal mode, nothing half
    /// typed).
    fn key_context(&self) -> KeyContext {
        let mut context = KeyContext::default();
        context.add("Editor");
        if let Some(analyze) = &self.analyze {
            // Analyze mode has its own keys; Space is free unless typing
            // (then Ctrl+V pastes into the filter).
            if analyze.input.is_none() {
                context.add("vim_normal");
            } else {
                context.add("TextArea");
            }
            return context;
        }
        // A search (/, Ctrl+F) or command (:) being typed: Ctrl+V pastes.
        if self.editor.as_ref().is_some_and(|editor| editor.command_line().is_some()) {
            context.add("TextArea");
        }
        if self.keymap == Keymap::VsCode {
            context.add("vscode");
        }
        let space_is_free = self
            .editor
            .as_ref()
            .is_some_and(|editor| editor.mode() == Mode::Normal && !editor.is_awaiting_key());
        if space_is_free {
            context.add("vim_normal");
        }
        context
    }

    /// Asks to close the pane. With unsaved changes the first request only
    /// shows a warning; asking again confirms. Returns whether to close.
    pub fn request_close(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.is_modified() || self.close_warned {
            return true;
        }
        self.close_warned = true;
        self.set_message(
            "Unsaved changes: close again to discard them, or :w to save".into(),
            cx,
        );
        false
    }

    // ----- Loading and background work ----------------------------------------

    /// Reads the file and its git version on a background thread.
    fn load(path: PathBuf, cx: &mut Context<Self>) -> Task<()> {
        let read = cx.background_executor().spawn(async move {
            let buffer = Buffer::open(&path);
            let base = git_head_text(&path);
            (buffer, base)
        });
        cx.spawn(async move |this, cx| {
            let (buffer, base) = read.await;
            let _ = this.update(cx, |view, cx| {
                match buffer {
                    Ok(buffer) => {
                        // No language from the name: a log, by its content?
                        if view.language.is_none() {
                            let start: String = (0..buffer.line_count().min(20))
                                .map(|line| buffer.line(line) + "\n")
                                .collect();
                            view.language = nt_syntax::detect_with_text(&view.path, &start);
                        }
                        let mut editor = Editor::new(buffer);
                        editor.set_keymap(view.keymap);
                        view.editor = Some(editor);
                        if let Some(position) = view.pending_cursor.take() {
                            view.go_to(position, cx);
                        }
                    }
                    Err(error) => view.load_error = Some(format!("{error:#}")),
                }
                view.git_base = base.map(Arc::new);
                view.refresh_background_work(cx);
                cx.notify();
            });
        })
    }

    /// Every few seconds, reads the file's git version again (in the
    /// background) and re-marks the changed lines if it differs.
    fn watch_git_base(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(GIT_BASE_INTERVAL).await;
                let Ok(path) = this.update(cx, |view, _| view.path.clone()) else {
                    break; // The view is gone.
                };
                let base = cx
                    .background_executor()
                    .spawn(async move { git_head_text(&path) })
                    .await;
                let gone = this
                    .update(cx, |view, cx| {
                        if view.set_git_base(base, cx) {
                            view.restart_blame(cx);
                        }
                    })
                    .is_err();
                if gone {
                    break;
                }
            }
        })
    }

    /// Compares the file with `base` from now on. Returns whether it's
    /// another one than before.
    fn set_git_base(&mut self, base: Option<String>, cx: &mut Context<Self>) -> bool {
        if self.git_base.as_deref() == base.as_ref() {
            return false;
        }
        self.close_change(cx);
        self.git_base = base.map(Arc::new);
        if self.git_base.is_none() {
            self.line_changes = LineChanges::default();
        }
        // One being worked out is against the old version.
        self.changes_task = None;
        self.changes_version = None;
        self.refresh_line_changes(cx);
        cx.notify();
        true
    }

    /// Starts re-highlighting and re-diffing if the text changed since the
    /// last run (and no run is in progress).
    fn refresh_background_work(&mut self, cx: &mut Context<Self>) {
        self.refresh_highlights(cx);
        self.refresh_line_changes(cx);
    }

    fn refresh_highlights(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else { return };
        let version = editor.buffer().version();
        if self.highlighted_version == Some(version) || self.highlight_task.is_some() {
            return;
        }
        // A copy of the text is instant (ropes share their pieces); making it
        // one string, highlighting it and finding its widest line (for the
        // sideways scroll) can take a while in big files: in the background.
        let rope = editor.buffer().rope().clone();
        let language = self.language;
        let syntax = self.syntax.clone();
        let work = cx.background_executor().spawn(async move {
            let text = rope.to_string();
            let widest = text.lines().map(|line| line.trim_end_matches('\r').chars().count()).max().unwrap_or(0);
            let lines = language.map_or_else(Vec::new, |language| spans_by_line(&text, &syntax.highlight(language, &text)));
            (lines, widest)
        });
        self.highlight_task = Some(cx.spawn(async move |this, cx| {
            let (lines, widest) = work.await;
            let _ = this.update(cx, |view, cx| {
                view.highlights = lines;
                view.widest.set((version, widest));
                view.highlighted_version = Some(version);
                view.highlight_task = None;
                // The text may have changed meanwhile: go again if so.
                view.refresh_highlights(cx);
                cx.notify();
            });
        }));
    }

    fn refresh_line_changes(&mut self, cx: &mut Context<Self>) {
        let (Some(editor), Some(base)) = (&self.editor, &self.git_base) else {
            return;
        };
        let version = editor.buffer().version();
        if self.changes_version == Some(version) || self.changes_task.is_some() {
            return;
        }
        let rope = editor.buffer().rope().clone();
        let base = base.clone();
        let work = cx
            .background_executor()
            .spawn(async move { LineChanges::compute(&base, &rope.to_string()) });
        self.changes_task = Some(cx.spawn(async move |this, cx| {
            let changes = work.await;
            let _ = this.update(cx, |view, cx| {
                view.keep_place(|view| {
                    view.line_changes = changes;
                    view.follow_change();
                });
                view.changes_version = Some(version);
                view.changes_task = None;
                view.refresh_line_changes(cx);
                cx.notify();
            });
        }));
    }

    // ----- Input ----------------------------------------------------------------

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.ask.is_some() && event.keystroke.key == "escape" {
            return self.close_ask(window, cx);
        }
        // Keys the question box has no use for aren't for the text either.
        if self.ask.is_some() && !self.focus_handle.is_focused(window) {
            return;
        }
        let keystroke = &event.keystroke;
        let press = if keystroke.modifiers.platform {
            // Cmd (macOS) / Super (Linux) combinations are app shortcuts,
            // except Cmd+arrows in VS Code mode (line start/end, file
            // start/end, as on macOS).
            match self.keymap {
                Keymap::VsCode => platform_arrow(keystroke),
                Keymap::Vim => None,
            }
        } else {
            to_key_press(keystroke)
        };
        let Some(press) = press else {
            return;
        };
        self.transient_message = None;

        // Escape closes the open change, once it has nothing to do in the
        // text (leaving Vim's Insert mode, a search being typed).
        let busy = self.editor.as_ref().is_some_and(|editor| {
            editor.command_line().is_some() || (self.keymap == Keymap::Vim && editor.mode() != Mode::Normal)
        });
        if self.shows_change() && press.key == Key::Escape && !press.ctrl && !busy {
            self.close_change(cx);
            cx.stop_propagation();
            return;
        }

        if self.analyze.is_some() {
            self.analyze_key(press, keystroke, window, cx);
            cx.stop_propagation();
            return;
        }

        if self.diff_view.is_some() {
            // The diff view is read-only: Escape or q closes it.
            if matches!(press.key, Key::Escape | Key::Char('q')) {
                self.diff_view = None;
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }

        let Some(editor) = &mut self.editor else {
            return;
        };
        let row_height = f32::from(self.font.row_height());
        let visible = (f32::from(window.viewport_size().height) / row_height) as usize;
        editor.set_viewport_lines(visible.saturating_sub(3));

        if editor.handle_key(press) {
            cx.stop_propagation();
            self.after_edit(cx);
        }
    }

    /// After the editor handled a key: forward its requests, keep the
    /// cursor visible, refresh highlighting and the title.
    fn after_edit(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        for event in editor.take_events() {
            match event {
                EditorEvent::CopyToClipboard(text) => {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                }
                EditorEvent::Close => cx.emit(EditorViewEvent::Close),
                EditorEvent::Saved(lines) => {
                    let name = self.path.file_name().map_or_else(String::new, |name| name.to_string_lossy().into_owned());
                    let noun = if lines == 1 { "line" } else { "lines" };
                    cx.emit(EditorViewEvent::Notify(crate::toast::Toast::done(format!("Saved {name} · {lines} {noun}"))));
                }
                EditorEvent::SaveFailed(error) => {
                    cx.emit(EditorViewEvent::Notify(crate::toast::Toast::failed(format!("Not saved: {error}"))));
                }
            }
        }
        let cursor = editor.cursor();
        self.scroll
            .scroll_to_item(self.rows().row_of(cursor.line), ScrollStrategy::Nearest);
        let Some(editor) = &self.editor else { return };
        // And sideways, to the cursor's column.
        if self.cell_width > 0.0 {
            let raw = editor.buffer().line(cursor.line);
            let column = layout_line(&raw, &[], None, None, false).column_of(cursor.column);
            let width = self.cell_width;
            self.hscroll.reveal(column as f32 * width, width, width * 4.0);
        }

        let modified = self.is_modified();
        if !modified {
            self.conflict = None; // Saved: there's one version again.
        }
        if modified != self.was_modified {
            self.was_modified = modified;
            self.close_warned = false;
            cx.emit(EditorViewEvent::TitleChanged);
        }
        self.refresh_background_work(cx);
        cx.notify();
    }

    /// Shows `message` in the status line until the next key.
    fn set_message(&mut self, message: String, cx: &mut Context<Self>) {
        self.transient_message = Some(message);
        cx.notify();
    }

    /// Says what happened to the file: in the status line, and as a toast.
    fn notify_file(&mut self, message: String, error: bool, cx: &mut Context<Self>) {
        let toast = if error { crate::toast::Toast::failed(message.clone()) } else { crate::toast::Toast::done(message.clone()) };
        cx.emit(EditorViewEvent::Notify(toast));
        self.set_message(message, cx);
    }

    fn save_file(&mut self, cx: &mut Context<Self>) {
        if let Some(editor) = &mut self.editor {
            editor.save();
        }
        self.after_edit(cx);
    }

    /// Shows the diff against the last commit (if it isn't shown).
    pub fn show_diff(&mut self, cx: &mut Context<Self>) {
        if self.diff_view.is_none() {
            self.toggle_diff_view(cx);
        }
    }

    fn toggle_diff_view(&mut self, cx: &mut Context<Self>) {
        if self.diff_view.take().is_some() {
            cx.notify();
            return;
        }
        // Re-read the committed version: there may have been a commit since.
        if self.set_git_base(git_head_text(&self.path), cx) {
            self.restart_blame(cx);
        }
        match (&self.editor, &self.git_base) {
            (Some(editor), Some(base)) => {
                self.diff_view = Some(diff_rows(base, &editor.buffer().to_text()));
            }
            _ => self.set_message(
                "No diff: the file isn't committed in a git repository".into(),
                cx,
            ),
        }
        self.refresh_line_changes(cx);
        cx.notify();
    }

    /// Any click in the pane focuses it.
    fn on_mouse_down(&mut self, _: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        cx.emit(EditorViewEvent::Focused);
    }

    /// Right-click: focus, then ask the workspace for the editor menu.
    fn on_right_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        cx.emit(EditorViewEvent::Focused);
        cx.emit(EditorViewEvent::ContextMenu(event.position, self.line_at(event.position.y)));
    }

    /// The line of the text at window y-coordinate `y`, if there's one.
    fn line_at(&self, y: Pixels) -> Option<usize> {
        let editor = self.editor.as_ref()?;
        if self.analyze.is_some() || self.diff_view.is_some() {
            return None;
        }
        let scrolled = self.scroll.0.borrow().base_handle.offset().y;
        let row = (f32::from(y - self.origin.get().y - scrolled) / f32::from(self.row_height)).floor();
        if row < 0.0 {
            return None;
        }
        match self.rows().get(row as usize) {
            rows::Row::Line(line) if line < editor.buffer().line_count() => Some(line),
            _ => None,
        }
    }

    /// The text position under window x-coordinate `x` on line `line`.
    /// Past the end of the line, it's the line's end.
    fn position_at(&self, line: usize, x: Pixels, window: &mut Window) -> Option<Position> {
        let editor = self.editor.as_ref()?;
        let metrics = CellMetrics::measure(&self.font, window);
        let gutter = self.gutter_width(metrics);
        let text_x = (f32::from(x - self.origin.get().x - gutter) + self.hscroll.offset()).max(0.0);
        // Round to the nearest gap between chars, as text editors do.
        let display_column = (text_x / f32::from(metrics.width) + 0.5) as usize;
        let raw = editor.buffer().line(line);
        let length = raw.chars().count();
        let layout = layout_line(&raw, &[], None, None, false);
        let column = if display_column >= layout.column_of(length) {
            length
        } else {
            layout.index_at(display_column)
        };
        Some(Position::new(line, column))
    }

    /// Ctrl+click on text line `line` at window x-coordinate `x`: opens the
    /// link there, if there's one. Returns whether it did.
    fn open_link_at(&mut self, line: usize, x: Pixels, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(editor) = &self.editor else { return false };
        let metrics = CellMetrics::measure(&self.font, window);
        let text_x = f32::from(x - self.origin.get().x - self.gutter_width(metrics)) + self.hscroll.offset();
        let raw = editor.buffer().line(line);
        let layout = layout_line(&raw, &[], None, None, false);
        let column = (text_x / f32::from(metrics.width)).floor();
        let length = raw.chars().count();
        if column < 0.0 || column as usize >= layout.column_of(length) {
            return false;
        }
        let index = layout.index_at(column as usize);
        let byte = raw.char_indices().nth(index).map_or(raw.len(), |(byte, _)| byte);
        self.open_link(nt_syntax::link_at(&raw, byte), cx)
    }

    /// The same on row `row` of Analyze mode.
    fn open_analyze_link_at(&mut self, row: usize, x: Pixels, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(text) = self.analyze.as_ref().and_then(|analyze| analyze.rows().get(row)).map(|row| row.text.clone()) else {
            return false;
        };
        let metrics = CellMetrics::measure(&self.font, window);
        let text_x = f32::from(x - self.origin.get().x - self.analyze_gutter_width(metrics)) + self.hscroll.offset();
        let column = (text_x / f32::from(metrics.width)).floor();
        // As shown: tabs expanded, one column per char.
        let (shown, _) = analyze::display_text(&text, &[]);
        let Some((byte, _)) = (column >= 0.0).then(|| shown.char_indices().nth(column as usize)).flatten() else {
            return false;
        };
        self.open_link(nt_syntax::link_at(&shown, byte), cx)
    }

    fn open_link(&mut self, link: Option<String>, cx: &mut Context<Self>) -> bool {
        let Some(link) = link else { return false };
        open_in_browser(&link);
        self.notify_file(format!("Opening {link}"), false, cx);
        true
    }

    /// The left button went down on text line `line`: place the cursor
    /// (2 clicks: the word, 3: the line; Shift: extend the selection).
    fn press_line(
        &mut self,
        line: usize,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(position) = self.position_at(line, event.position.x, window) else {
            return;
        };
        self.dragging = true;
        if let Some(editor) = &mut self.editor {
            editor.mouse_down(position, event.click_count, event.modifiers.shift);
        }
        cx.notify();
    }

    /// The left button was released: a middle click pastes what's selected.
    fn on_mouse_up(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.dragging) {
            crate::primary::set(self.editor.as_ref().and_then(Editor::selected_text), cx);
        }
    }

    /// Middle click: pastes the text selected last (in any program) where
    /// clicked; into the search or command, while one is typed.
    fn on_middle_mouse_down(&mut self, line: Option<usize>, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        window.focus(&self.focus_handle, cx);
        cx.emit(EditorViewEvent::Focused);
        // The diff only shows the text.
        if self.diff_view.is_some() {
            return;
        }
        let Some(text) = crate::primary::get(cx) else { return };
        let typing = self.editor.as_ref().is_some_and(|editor| editor.command_line().is_some());
        let position = line.filter(|_| !typing).and_then(|line| self.position_at(line, event.position.x, window));
        match (position, &mut self.editor) {
            (Some(position), Some(editor)) => {
                editor.paste_at(position, &text);
                self.after_edit(cx);
            }
            _ => self.paste_string(&text, cx),
        }
    }

    /// The mouse moved over text line `line`: while dragging, select to it.
    fn drag_over_line(
        &mut self,
        line: usize,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.dragging {
            return;
        }
        if event.pressed_button != Some(MouseButton::Left) {
            self.dragging = false; // Released outside the pane.
            return;
        }
        let Some(position) = self.position_at(line, event.position.x, window) else {
            return;
        };
        if let Some(editor) = &mut self.editor
            && editor.cursor() != position
        {
            editor.mouse_drag(position);
            cx.notify();
        }
    }

    // ----- Actions --------------------------------------------------------------

    fn save(&mut self, _: &Save, _: &mut Window, cx: &mut Context<Self>) {
        self.save_file(cx);
    }

    fn toggle_diff(&mut self, _: &ToggleDiff, _: &mut Window, cx: &mut Context<Self>) {
        self.toggle_diff_view(cx);
    }

    fn toggle_whitespace(&mut self, _: &ToggleWhitespace, _: &mut Window, cx: &mut Context<Self>) {
        self.show_whitespace = !self.show_whitespace;
        let state = if self.show_whitespace { "on" } else { "off" };
        self.set_message(format!("Whitespace marks {state}"), cx);
    }

    fn toggle_line_numbers(
        &mut self,
        _: &ToggleLineNumbers,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_line_numbers = !self.show_line_numbers;
        let state = if self.show_line_numbers { "on" } else { "off" };
        self.set_message(format!("Line numbers {state}"), cx);
    }

    /// `SPC f Y`, Ctrl+Alt+Shift+C: the path from the project folder (the
    /// full path for a file outside it).
    fn copy_relative_file_path(&mut self, _: &CopyRelativeFilePath, _: &mut Window, cx: &mut Context<Self>) {
        let path = self.display_path.clone();
        cx.write_to_clipboard(ClipboardItem::new_string(path.clone()));
        self.notify_file(format!("Copied {path}"), false, cx);
    }

    /// `SPC f y`, Alt+Shift+C: puts the file's full path on the clipboard.
    fn copy_file_path(&mut self, _: &CopyFilePath, _: &mut Window, cx: &mut Context<Self>) {
        let path = self.path().display().to_string();
        cx.write_to_clipboard(ClipboardItem::new_string(path.clone()));
        self.notify_file(format!("Copied {path}"), false, cx);
    }

    fn open_on_remote(&mut self, _: &OpenOnRemote, _: &mut Window, cx: &mut Context<Self>) {
        self.remote_link(true, cx);
    }

    fn copy_remote_link(&mut self, _: &CopyRemoteLink, _: &mut Window, cx: &mut Context<Self>) {
        self.remote_link(false, cx);
    }

    /// The selected lines (or the cursor's) on the repository's website:
    /// opens them in the browser (`open`), or copies the link.
    fn remote_link(&mut self, open: bool, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else { return };
        let (first, last) = match editor.selection() {
            Some(selection) => (selection.start.line + 1, selection.end.line + 1),
            None => (editor.cursor().line + 1, editor.cursor().line + 1),
        };
        // Lines changed since the last commit aren't on the website yet.
        let changed = !self.line_changes.is_empty() || editor.buffer().is_modified();
        let path = self.path.clone();
        let work = cx.background_executor().spawn(async move {
            let (repo, relative) = nt_git::Repository::of_file(&path)?;
            repo.web_link(&relative, first, last)
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |view, cx| {
                let link = match result {
                    Ok(link) => link,
                    Err(error) => return view.notify_file(format!("No web link: {error:#}"), true, cx),
                };
                let mut note = String::new();
                if !link.pinned {
                    note.push_str(" (not pushed: the link is to the branch)");
                }
                if changed {
                    note.push_str(" (uncommitted changes: lines may differ)");
                }
                if open {
                    open_in_browser(&link.url);
                    view.notify_file(format!("Opened {}{note}", link.url), false, cx);
                } else {
                    cx.write_to_clipboard(ClipboardItem::new_string(link.url.clone()));
                    view.notify_file(format!("Copied {}{note}", link.url), false, cx);
                }
            });
        })
        .detach();
    }

    /// Copy: the selection (VS Code: the line, if nothing is selected).
    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if self.analyze.is_some() {
            self.copy_analyze_rows(false, cx);
            return;
        }
        let text = self.editor.as_mut().and_then(Editor::copy_selection);
        if let Some(text) = text {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
        self.after_edit(cx);
    }

    /// Cut: like copy, then deletes it.
    fn cut(&mut self, _: &Cut, _: &mut Window, cx: &mut Context<Self>) {
        if self.analyze.is_some() {
            return;
        }
        let text = self.editor.as_mut().and_then(Editor::cut_selection);
        if let Some(text) = text {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
        self.after_edit(cx);
    }

    /// Runs `command` on the editor (if loaded), then updates the view.
    fn edit(&mut self, cx: &mut Context<Self>, command: impl FnOnce(&mut Editor)) {
        if self.analyze.is_some() {
            return; // Read-only.
        }
        if let Some(editor) = &mut self.editor {
            self.transient_message = None;
            command(editor);
            self.after_edit(cx);
        }
    }

    fn undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) {
        self.edit(cx, Editor::undo);
    }

    fn redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) {
        self.edit(cx, Editor::redo);
    }

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.edit(cx, Editor::select_all);
    }

    fn select_line(&mut self, _: &SelectLine, _: &mut Window, cx: &mut Context<Self>) {
        self.edit(cx, Editor::select_line);
    }

    fn delete_line(&mut self, _: &DeleteLine, _: &mut Window, cx: &mut Context<Self>) {
        self.edit(cx, Editor::delete_lines);
    }

    /// Ctrl+/: comments the lines out (or in), with the language's marker.
    fn toggle_comment(&mut self, _: &ToggleComment, _: &mut Window, cx: &mut Context<Self>) {
        match self.language.and_then(nt_syntax::line_comment) {
            Some(prefix) => self.edit(cx, |editor| editor.toggle_comment(prefix)),
            None => self.set_message("This file type has no line comments".into(), cx),
        }
    }

    /// Ctrl+D in notes / `SPC i d`: the date and time at the cursor.
    fn insert_date_time(&mut self, _: &InsertDateTime, _: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.editor else { return };
        if self.analyze.is_some() || self.diff_view.is_some() {
            return;
        }
        editor.paste_text(&jiff::Zoned::now().strftime("%Y-%m-%d %H:%M").to_string());
        self.after_edit(cx);
    }

    fn find_in_file(&mut self, _: &FindInFile, _: &mut Window, cx: &mut Context<Self>) {
        self.edit(cx, Editor::start_find);
    }

    fn find_next(&mut self, _: &FindNext, _: &mut Window, cx: &mut Context<Self>) {
        self.edit(cx, |editor| editor.find_next(true));
    }

    fn find_previous(&mut self, _: &FindPrevious, _: &mut Window, cx: &mut Context<Self>) {
        self.edit(cx, |editor| editor.find_next(false));
    }

    fn go_to_line(&mut self, _: &GoToLine, _: &mut Window, cx: &mut Context<Self>) {
        self.edit(cx, Editor::start_go_to_line);
    }

    fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else { return };
        if let Some(text) = item.text() {
            return self.paste_string(&text, cx);
        }
        let image = item.entries().iter().find_map(|entry| match entry {
            gpui::ClipboardEntry::Image(image) => Some(image.clone()),
            _ => None,
        });
        if let Some(image) = image {
            cx.emit(EditorViewEvent::PasteImage(image));
        }
    }

    /// Pastes at the cursor, or into what's being typed.
    fn paste_string(&mut self, text: &str, cx: &mut Context<Self>) {
        if let Some(input) = self.analyze.as_mut().and_then(|analyze| analyze.input.as_mut()) {
            if let Some(line) = crate::line_input::one_line(text) {
                input.insert(&line);
                cx.notify();
            }
            return;
        }
        if self.analyze.is_none()
            && let Some(editor) = &mut self.editor
        {
            editor.paste_text(text);
            self.after_edit(cx);
        }
    }

    // ----- Analyze mode ---------------------------------------------------------

    fn toggle_analyze(&mut self, _: &ToggleAnalyze, _: &mut Window, cx: &mut Context<Self>) {
        if self.analyze.is_some() {
            self.leave_analyze();
            cx.notify();
        } else {
            self.enter_analyze(cx);
        }
    }

    /// Turns Analyze mode on, with the filters it had last time (re-run,
    /// as the file may have changed), at the cursor's line.
    fn enter_analyze(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else { return };
        self.diff_view = None;
        let rows = analyze::file_rows(&editor.buffer().to_text());
        let line = editor.cursor().line;
        let mut view = AnalyzeView {
            filters: Vec::new(),
            stages: vec![rows],
            selected: 0,
            input: None,
            preview: None,
            preview_error: None,
            preview_task: None,
            anchor_line: None,
            error: None,
            task: None,
            scroll: UniformListScrollHandle::new(),
            widest: None,
        };
        view.select_near(Some(line));
        self.analyze = Some(view);
        // Both start at the left; the editor scrolls to its cursor again.
        self.hscroll.set_offset(0.0);
        let filters = std::mem::take(&mut self.analyze_filters);
        self.run_filters(filters, cx);
        cx.notify();
    }

    /// Turns Analyze mode off, keeping its filters for next time.
    fn leave_analyze(&mut self) {
        if let Some(analyze) = self.analyze.take() {
            self.analyze_filters = analyze.filters;
            self.hscroll.set_offset(0.0);
        }
    }

    /// Runs grep with each of `filters` in turn, on the rows shown, in the
    /// background; then shows the result. Stops at the first that fails.
    fn run_filters(&mut self, filters: Vec<String>, cx: &mut Context<Self>) {
        let Some(analyze) = &mut self.analyze else { return };
        if filters.is_empty() {
            return;
        }
        let input = analyze.base_rows().to_vec();
        let work = cx.background_executor().spawn(async move {
            let mut stages = Vec::new();
            let mut error = None;
            let mut rows = input;
            for filter in &filters {
                match analyze::run_grep(filter, &rows) {
                    Ok(result) => {
                        rows = result;
                        stages.push((filter.clone(), rows.clone()));
                    }
                    Err(message) => {
                        error = Some(message);
                        break;
                    }
                }
            }
            (stages, error)
        });
        analyze.error = None;
        analyze.task = Some(cx.spawn(async move |this, cx| {
            let (stages, error) = work.await;
            let _ = this.update(cx, |view, cx| {
                let Some(analyze) = &mut view.analyze else { return };
                let line = analyze.selected_line();
                for (filter, rows) in stages {
                    analyze.filters.push(filter);
                    analyze.stages.push(rows);
                }
                analyze.error = error;
                analyze.task = None;
                analyze.preview = None;
                analyze.preview_error = None;
                let line = analyze.anchor_line.take().or(line);
                analyze.select_near(line);
                cx.notify();
            });
        }));
    }

    /// A key in Analyze mode.
    fn analyze_key(&mut self, press: KeyPress, keystroke: &gpui::Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        let row_height = f32::from(self.font.row_height());
        let page = ((f32::from(window.viewport_size().height) / row_height) as usize)
            .saturating_sub(3)
            .max(1);
        let Some(analyze) = &mut self.analyze else { return };

        // Typing a grep: the rows follow what's typed.
        if let Some(input) = &mut analyze.input {
            let before = input.text().to_string();
            match input.key(keystroke) {
                LineKey::Cancel => {
                    analyze.input = None;
                    analyze.end_preview();
                }
                LineKey::Submit => {
                    let filter = input.text().trim().to_string();
                    analyze.input = None;
                    let ready = analyze.preview_task.is_none() && analyze.preview_error.is_none();
                    match analyze.preview.take() {
                        // The preview is this grep's result: keep it.
                        Some((typed, rows)) if ready && typed == filter => {
                            analyze.filters.push(filter);
                            analyze.stages.push(rows);
                            analyze.preview_error = None;
                            analyze.error = None;
                            analyze.anchor_line = None;
                        }
                        preview => {
                            // Still running (or failed): keep showing the
                            // preview until the real run finishes.
                            analyze.preview = preview;
                            analyze.preview_task = None;
                            if filter.is_empty() {
                                analyze.end_preview();
                            } else {
                                self.run_filters(vec![filter], cx);
                            }
                        }
                    }
                }
                LineKey::Changed | LineKey::Ignored => {}
            }
            let changed = self
                .analyze
                .as_ref()
                .and_then(|analyze| analyze.input.as_ref())
                .is_some_and(|input| input.text() != before);
            if changed {
                self.update_preview(cx);
            }
            cx.notify();
            return;
        }

        let selected = analyze.selected;
        let last = analyze.rows().len().saturating_sub(1);
        match (press.key, press.ctrl) {
            (Key::Char('j') | Key::Down, false) => analyze.select(selected + 1),
            (Key::Char('k') | Key::Up, false) => analyze.select(selected.saturating_sub(1)),
            (Key::Char('d'), true) => analyze.select(selected + page / 2),
            (Key::Char('u'), true) => analyze.select(selected.saturating_sub(page / 2)),
            (Key::PageDown, _) | (Key::Char('f'), true) => analyze.select(selected + page),
            (Key::PageUp, _) | (Key::Char('b'), true) => {
                analyze.select(selected.saturating_sub(page));
            }
            (Key::Char('g') | Key::Home, false) => analyze.select(0),
            (Key::Char('G') | Key::End, false) => analyze.select(last),
            // Next / previous match (skipping context lines).
            (Key::Char('n'), false) => {
                let next = analyze.rows()[selected.min(last)..]
                    .iter()
                    .skip(1)
                    .position(|row| !row.context)
                    .map_or(selected, |offset| selected + 1 + offset);
                analyze.select(next);
            }
            (Key::Char('N'), false) => {
                let previous = analyze.rows()[..selected.min(last + 1)]
                    .iter()
                    .rposition(|row| !row.context)
                    .unwrap_or(selected);
                analyze.select(previous);
            }
            // Type a grep.
            (Key::Char('/' | '|' | 'i' | 'a'), false) => {
                analyze.input = Some(LineInput::default());
                analyze.anchor_line = analyze.selected_line();
                analyze.error = None;
            }
            // Undo the last grep, or all of them.
            (Key::Backspace | Key::Char('u'), false) => {
                if analyze.filters.pop().is_some() {
                    let line = analyze.selected_line();
                    analyze.stages.pop();
                    analyze.error = None;
                    analyze.select_near(line);
                }
            }
            (Key::Char('c'), false) => {
                let line = analyze.selected_line();
                analyze.filters.clear();
                analyze.stages.truncate(1);
                analyze.error = None;
                analyze.select_near(line);
            }
            // Copy the highlighted line, or every line shown.
            (Key::Char('y'), false) => self.copy_analyze_rows(false, cx),
            (Key::Char('Y'), false) => self.copy_analyze_rows(true, cx),
            // Open the highlighted line in the editor.
            (Key::Enter | Key::Char('o'), false) => self.open_analyze_line(cx),
            (Key::Escape | Key::Char('q'), false) => self.leave_analyze(),
            _ => return,
        }
        cx.notify();
    }

    /// Runs the grep being typed, shortly after the last key (so fast
    /// typing doesn't start a grep per key), and shows its result.
    fn update_preview(&mut self, cx: &mut Context<Self>) {
        let Some(analyze) = &mut self.analyze else { return };
        let Some(typed) = analyze.input.as_ref().map(|input| input.text().trim().to_string()) else {
            return;
        };
        if typed.is_empty() {
            // Nothing typed yet: the rows before this grep.
            analyze.preview_task = None;
            analyze.preview = None;
            analyze.preview_error = None;
            let line = analyze.anchor_line;
            analyze.select_near(line);
            return;
        }
        let input = analyze.base_rows().to_vec();
        let executor = cx.background_executor().clone();
        // Replacing the task cancels the previous key's grep.
        analyze.preview_task = Some(cx.spawn(async move |this, cx| {
            executor.timer(PREVIEW_DELAY).await;
            let filter = typed.clone();
            let result = executor
                .spawn(async move { analyze::run_grep(&filter, &input) })
                .await;
            let _ = this.update(cx, |view, cx| {
                let Some(analyze) = &mut view.analyze else { return };
                let still_typed = analyze
                    .input
                    .as_ref()
                    .is_some_and(|input| input.text().trim() == typed);
                if !still_typed {
                    return;
                }
                analyze.preview_task = None;
                match result {
                    Ok(rows) => {
                        analyze.preview = Some((typed, rows));
                        analyze.preview_error = None;
                        let line = analyze.anchor_line;
                        analyze.select_near(line);
                    }
                    Err(message) => analyze.preview_error = Some(message),
                }
                cx.notify();
            });
        }));
    }

    /// Leaves Analyze mode with the cursor on the highlighted row's line.
    fn open_analyze_line(&mut self, cx: &mut Context<Self>) {
        let Some(line) = self.analyze.as_ref().and_then(AnalyzeView::selected_line) else {
            return;
        };
        self.go_to(Position::new(line, 0), cx);
    }

    /// Copies the highlighted row, or (`all`) every row shown.
    fn copy_analyze_rows(&mut self, all: bool, cx: &mut Context<Self>) {
        let Some(analyze) = &self.analyze else { return };
        let rows = analyze.rows();
        let (text, count) = if all {
            let lines: Vec<&str> = rows.iter().map(|row| row.text.as_str()).collect();
            (lines.join("\n") + "\n", lines.len())
        } else {
            match rows.get(analyze.selected) {
                Some(row) => (row.text.clone(), 1),
                None => return,
            }
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        let noun = if count == 1 { "line" } else { "lines" };
        self.set_message(format!("Copied {count} {noun}"), cx);
    }

    /// Builds Analyze mode's rows in `range`.
    fn render_analyze_rows(
        &mut self,
        range: std::ops::Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(analyze) = &self.analyze else {
            return Vec::new();
        };
        let metrics = CellMetrics::measure(&self.font, window);
        let line_count = self
            .editor
            .as_ref()
            .map_or(1, |editor| editor.buffer().line_count());
        let digits = line_count.to_string().len().max(3);
        let shift = px(self.hscroll.offset());
        let match_style = HighlightStyle {
            color: Some(chrome::text_on_accent().into()),
            background_color: Some(syntax_theme::color(nt_syntax::HighlightKind::Number).into()),
            font_weight: Some(gpui::FontWeight::BOLD),
            ..HighlightStyle::default()
        };

        range
            .filter_map(|index| analyze.rows().get(index).map(|row| (index, row)))
            .map(|(index, row)| {
                let is_selected = index == analyze.selected;
                let number = row
                    .line
                    .map_or(" ".repeat(digits), |line| format!("{:>digits$}", line + 1));
                let (text, matches) = analyze::display_text(&row.text, &row.matches);
                // The file's own colours (code, logs), as in the editor, and
                // the matches in theirs. Context lines stay dimmed.
                let spans = row
                    .line
                    .filter(|_| !row.context)
                    .and_then(|line| self.highlights.get(line))
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                // Cut, as GPUI combines overlapping styles in any order.
                let colors = analyze::outside_matches(analyze::display_spans(&row.text, spans), &matches);
                let colors = colors.into_iter().map(|(range, kind)| {
                    let color = Some(syntax_theme::color(kind).into());
                    (range, HighlightStyle { color, ..HighlightStyle::default() })
                });
                let matches = matches.into_iter().map(|range| (range, match_style));
                let highlights: Vec<_> = gpui::combine_highlights(colors, matches).collect();
                let text_color = if row.context {
                    syntax_theme::line_number()
                } else {
                    syntax_theme::text()
                };
                let number_color = if is_selected {
                    syntax_theme::current_line_number()
                } else {
                    syntax_theme::line_number()
                };
                div()
                    .id(index)
                    .flex()
                    .h(metrics.height)
                    // As tall as the row: the default is taller, and pushes
                    // the bottom of the text (`_`, `g`) out of it.
                    .line_height(metrics.height)
                    .whitespace_nowrap()
                    .when(is_selected, |d| d.bg(syntax_theme::current_line()))
                    .child(
                        div()
                            .flex_shrink_0()
                            .pl(MARKER_WIDTH)
                            .text_color(number_color)
                            .child(format!(" {number} ")),
                    )
                    // Moved left by the sideways scroll; the numbers stay.
                    .child(
                        div().flex_1().h_full().overflow_hidden().child(
                            div()
                                .ml(-shift)
                                .text_color(text_color)
                                .child(StyledText::new(text).with_highlights(highlights)),
                        ),
                    )
                    // Click highlights the line; double-click opens it.
                    // Ctrl+click (Cmd+click on macOS) on a link opens it.
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            if event.modifiers.secondary(cx) && this.open_analyze_link_at(index, event.position.x, window, cx) {
                                cx.stop_propagation();
                            }
                        }),
                    )
                    .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                        if let Some(analyze) = &mut this.analyze {
                            analyze.selected = index;
                        }
                        if event.click_count() == 2 {
                            this.open_analyze_line(cx);
                        }
                        cx.notify();
                    }))
                    .into_any_element()
            })
            .collect()
    }

    // ----- Rendering ------------------------------------------------------------

    /// Width of what's left of the text: the blame column (if shown) and the
    /// gutter.
    fn gutter_width(&self, metrics: CellMetrics) -> Pixels {
        self.blame_width(metrics) + self.numbers_width(metrics)
    }

    /// Width of the gutter: change marker plus line numbers.
    fn numbers_width(&self, metrics: CellMetrics) -> Pixels {
        let lines = self
            .editor
            .as_ref()
            .map_or(1, |editor| editor.buffer().line_count());
        if !self.show_line_numbers {
            // Just the change marker and a cell of space.
            return MARKER_WIDTH + metrics.width;
        }
        let digits = lines.to_string().len().max(3);
        MARKER_WIDTH + metrics.width * (digits + 2) as f32
    }

    /// Width of Analyze mode's line numbers (they're always shown there).
    fn analyze_gutter_width(&self, metrics: CellMetrics) -> Pixels {
        let lines = self.editor.as_ref().map_or(1, |editor| editor.buffer().line_count());
        MARKER_WIDTH + metrics.width * (lines.to_string().len().max(3) + 2) as f32
    }

    /// Builds the editor's rows in `range` (only visible ones are asked for).
    fn render_lines(
        &mut self,
        range: std::ops::Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(editor) = &self.editor else {
            return Vec::new();
        };
        let metrics = CellMetrics::measure(&self.font, window);
        let gutter = self.numbers_width(metrics);
        let blame = self.blame_width(metrics);
        // The first row that's whole: the one above may be mostly hidden.
        let scrolled = f32::from(-self.scroll.0.borrow().base_handle.offset().y);
        let first_row = (scrolled / f32::from(self.row_height) - 0.1).ceil().max(0.0) as usize;
        let is_focused = self.focus_handle.is_focused(window);
        let buffer = editor.buffer();
        let cursor = editor.cursor();
        let selection = editor.selection();
        let insert_mode = editor.mode() == Mode::Insert;
        let digits = buffer.line_count().to_string().len().max(3);
        let show_numbers = self.show_line_numbers;
        let shift = px(self.hscroll.offset());

        let rows = self.rows();
        range
            .map(|row_index| {
                let line = match rows.get(row_index) {
                    rows::Row::Line(line) => line,
                    other => return self.render_change_row(other, metrics, gutter, blame, shift, cx),
                };
                let raw = buffer.line(line);
                // One of the open change's lines: its changed words.
                let changed = self.changed_words(line);
                let spans = self.highlights.get(line).map(Vec::as_slice).unwrap_or(&[]);

                // Selected chars on this line, if any.
                let selected = selection.and_then(|selection| {
                    if line < selection.start.line || line > selection.end.line {
                        return None;
                    }
                    if selection.linewise {
                        return Some(0..usize::MAX);
                    }
                    let from = if line == selection.start.line {
                        selection.start.column
                    } else {
                        0
                    };
                    let to = if line == selection.end.line {
                        selection.end.column + 1
                    } else {
                        usize::MAX
                    };
                    Some(from..to)
                });
                let is_cursor_line = line == cursor.line;
                let block_cursor =
                    (is_cursor_line && is_focused && !insert_mode).then_some(cursor.column);
                let mut layout = layout_line(&raw, spans, selected, block_cursor, self.show_whitespace);
                layout.brighten_comments(changed.unwrap_or(&[]));
                // Tabs make a line wider than its char count: keep the
                // widest line's measure right for the sideways scroll.
                let (version, widest) = self.widest.get();
                let width = layout.column_of(usize::MAX);
                if width > widest {
                    self.widest.set((version, width));
                }

                // Gutter: git change marker, then the line number.
                let marker = match self.line_changes.status(line) {
                    _ if changed.is_some() => Some(syntax_theme::added()),
                    LineStatus::Added => Some(syntax_theme::added()),
                    LineStatus::Modified => Some(syntax_theme::modified()),
                    LineStatus::Unchanged if self.line_changes.has_deletion_before(line) => {
                        Some(syntax_theme::removed())
                    }
                    LineStatus::Unchanged => None,
                };
                let number_color = if is_cursor_line {
                    syntax_theme::current_line_number()
                } else {
                    syntax_theme::line_number()
                };
                let gutter_element = div()
                    .flex()
                    .flex_shrink_0()
                    .w(gutter)
                    .h_full()
                    // The git mark: a click opens the change, or closes it.
                    .child(
                        div()
                            .id(("change-mark", line))
                            .w(MARKER_WIDTH)
                            .h_full()
                            .flex()
                            .when_some(marker, |d, color| {
                                d.child(div().w(px(3.0)).h_full().bg(color))
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _, window, cx| {
                                            cx.stop_propagation();
                                            window.focus(&this.focus_handle, cx);
                                            this.toggle_change(line, cx);
                                        }),
                                    )
                            }),
                    )
                    .child(div().text_color(number_color).child(if show_numbers {
                        format!(" {:>digits$} ", line + 1)
                    } else {
                        " ".to_string()
                    }));

                // Text, with the cursor drawn underneath it.
                let mut text_area = div().relative().flex_1().h_full().overflow_hidden();
                if let Some(words) = changed {
                    text_area = text_area.children(change::word_marks(&layout, words, syntax_theme::added(), metrics, shift));
                }
                if is_cursor_line && is_focused {
                    let x = metrics.width * layout.column_of(cursor.column) as f32 - shift;
                    let width = if insert_mode { px(2.0) } else { metrics.width };
                    text_area = text_area.child(
                        div()
                            .absolute()
                            .left(x)
                            .top_0()
                            .w(width)
                            .h_full()
                            .bg(syntax_theme::cursor()),
                    );
                }
                // In the flow as before, moved left by the sideways scroll.
                text_area = text_area.child(div().ml(-shift).child(styled_text(&layout)));

                let mut row = div()
                    .flex()
                    .w_full()
                    .h(metrics.height)
                    // As tall as the row: the default is taller, and pushes
                    // the bottom of the text (`_`, `g`) out of it.
                    .line_height(metrics.height)
                    .whitespace_nowrap()
                    .children(self.render_blame(line, row_index == first_row, metrics, cx))
                    .child(gutter_element)
                    .child(text_area)
                    // Clicking puts the cursor there; dragging selects.
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            if event.modifiers.secondary(cx) && this.open_link_at(line, event.position.x, window, cx) {
                                return;
                            }
                            this.press_line(line, event, window, cx);
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            this.on_middle_mouse_down(Some(line), event, window, cx);
                        }),
                    )
                    .on_mouse_move(
                        cx.listener(move |this, event: &MouseMoveEvent, window, cx| {
                            this.drag_over_line(line, event, window, cx);
                        }),
                    );
                if changed.is_some() {
                    row = row.bg(syntax_theme::added_background());
                } else if is_cursor_line && is_focused {
                    row = row.bg(syntax_theme::current_line());
                }
                row.into_any_element()
            })
            .collect()
    }

    /// Builds the diff view rows in `range`.
    fn render_diff_rows(
        &mut self,
        range: std::ops::Range<usize>,
        window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(rows) = &self.diff_view else {
            return Vec::new();
        };
        let metrics = CellMetrics::measure(&self.font, window);
        let digits = rows.len().to_string().len().max(3);
        let number = |n: Option<usize>| n.map_or(" ".repeat(digits), |n| format!("{n:>digits$}"));

        range
            .filter_map(|index| rows.get(index))
            .map(|row| {
                let (sign, background, sign_color) = match row.kind {
                    DiffRowKind::Unchanged => (" ", None, syntax_theme::line_number()),
                    DiffRowKind::Added => (
                        "+",
                        Some(syntax_theme::added_background()),
                        syntax_theme::added(),
                    ),
                    DiffRowKind::Removed => (
                        "-",
                        Some(syntax_theme::removed_background()),
                        syntax_theme::removed(),
                    ),
                };
                let text = layout_line(&row.text, &[], None, None, false).text;
                div()
                    .flex()
                    .h(metrics.height)
                    // As tall as the row: the default is taller, and pushes
                    // the bottom of the text (`_`, `g`) out of it.
                    .line_height(metrics.height)
                    .whitespace_nowrap()
                    .when_some(background, |d, color| d.bg(color))
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_color(syntax_theme::line_number())
                            .child(format!(
                                " {} {} ",
                                number(row.old_line),
                                number(row.new_line)
                            )),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_color(sign_color)
                            .child(format!("{sign} ")),
                    )
                    .child(div().text_color(syntax_theme::text()).child(text))
                    .into_any_element()
            })
            .collect()
    }

    /// The status line: mode, file, message or command line, position.
    fn render_status_line(&self) -> AnyElement {
        let mut bar = div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .h(chrome::EDITOR_STATUS_HEIGHT)
            .px(px(10.0))
            .text_color(chrome::hint_text())
            .text_xs()
            .gap_3();

        let Some(editor) = &self.editor else {
            return bar.into_any_element();
        };

        if let Some(analyze) = &self.analyze {
            return self.render_analyze_status(bar, analyze).into_any_element();
        }

        let (mode_name, mode_color) = if self.diff_view.is_some() {
            ("DIFF", syntax_theme::added())
        } else if self.keymap == Keymap::VsCode {
            (
                editor.mode_name(),
                syntax_theme::color(nt_syntax::HighlightKind::Type),
            )
        } else {
            (editor.mode_name(), mode_color(editor.mode()))
        };
        // The mode badge; clicking it switches Vim <-> VS Code keys.
        bar = bar.child(
            div()
                .id("editor-mode")
                .flex_shrink_0()
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(mode_color)
                .cursor_pointer()
                .child(mode_name)
                .on_click(|_, window, cx| window.dispatch_action(Box::new(ToggleKeymap), cx)),
        );

        // Middle: command line, leader hints, a message, or nothing.
        let middle = if let Some((prompt, line)) = editor.command_line() {
            let (label, hint) = match (self.keymap, prompt) {
                (Keymap::VsCode, '/') => ("Find: ".to_string(), "(Enter: next match, Esc: cancel)"),
                (Keymap::VsCode, _) => ("Go to line: ".to_string(), ""),
                _ => (prompt.to_string(), ""),
            };
            typed_line(label, render_line(line, chrome::bar_text()), hint.to_string())
        } else if self.diff_view.is_some() {
            "Diff against HEAD (Esc or q to close)".into_any_element()
        } else if let Some(message) = self.transient_message.as_deref().or(editor.message()) {
            message.to_string().into_any_element()
        } else {
            gpui::Empty.into_any_element()
        };
        bar = bar.child(div().flex_1().min_w_0().truncate().text_color(chrome::bar_text()).child(middle));

        let cursor = editor.cursor();
        let language = self.language.map_or("text", |language| language.name);
        let line_count = editor.buffer().line_count();
        // Where the screen is in the file, as Vim says it.
        let place = match crate::scrollbar::visible_range(&self.scroll) {
            Some((start, end)) if start <= 0.0 && end >= 0.999 => "All".to_string(),
            Some((start, _)) if start <= 0.0 => "Top".to_string(),
            Some((_, end)) if end >= 0.999 => "Bot".to_string(),
            Some((start, end)) => {
                let shown = (end - start).min(0.999);
                format!("{:.0}%", (start / (1.0 - shown) * 100.0).clamp(0.0, 100.0))
            }
            None => String::new(),
        };
        bar.child(div().flex_shrink_0().child(format!(
            "{language}  {}:{}  {}/{line_count} lines  {place}",
            cursor.line + 1,
            cursor.column + 1,
            cursor.line + 1,
        )))
        .into_any_element()
    }

    /// Marks on the scrollbar: changed lines (as in the gutter), the
    /// selection and the cursor.
    fn scrollbar_marks(&self) -> Vec<crate::scrollbar::Mark> {
        use crate::scrollbar::Mark;
        use nt_editor::LineStatus;
        let Some(editor) = &self.editor else { return Vec::new() };
        let rows = self.rows();
        let count = (editor.buffer().line_count() + rows.extra()).max(1) as f32;
        let row = |line: usize| rows.row_of(line) as f32;
        let mut marks = Vec::new();
        // Runs of changed lines, one mark each.
        let statuses = &self.line_changes.statuses;
        let mut line = 0;
        while line < statuses.len() {
            let status = statuses[line];
            if status == LineStatus::Unchanged {
                line += 1;
                continue;
            }
            let start = line;
            while line < statuses.len() && statuses[line] == status {
                line += 1;
            }
            marks.push(Mark {
                at: row(start) / count,
                length: (line - start) as f32 / count,
                color: if status == LineStatus::Added { syntax_theme::added() } else { syntax_theme::modified() },
                wide: false,
            });
        }
        for (line, deleted) in self.line_changes.deleted_before.iter().enumerate() {
            if *deleted {
                marks.push(Mark {
                    at: row(line) / count,
                    length: 0.0,
                    color: syntax_theme::removed(),
                    wide: false,
                });
            }
        }
        if let Some(nt_editor::Selection { start, end, .. }) = editor.selection() {
            let mut color = syntax_theme::selection();
            color.a = color.a.max(0.6);
            marks.push(Mark {
                at: row(start.line) / count,
                length: (row(end.line) - row(start.line) + 1.0) / count,
                color,
                wide: true,
            });
        }
        marks.push(Mark {
            at: row(editor.cursor().line) / count,
            length: 0.0,
            color: chrome::accent(),
            wide: true,
        });
        marks
    }
}

impl EditorView {
    /// The status line in Analyze mode: the grep being typed, or the
    /// filters applied and how many lines they kept.
    fn render_analyze_status(&self, bar: gpui::Div, analyze: &AnalyzeView) -> gpui::Div {
        let accent = syntax_theme::color(nt_syntax::HighlightKind::Function);
        let bar = bar.child(
            div()
                .id("editor-mode")
                .flex_shrink_0()
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(accent)
                .cursor_pointer()
                .child("ANALYZE")
                .on_click(|_, window, cx| window.dispatch_action(Box::new(ToggleAnalyze), cx)),
        );
        let rows = analyze.rows();
        let middle = if let Some(input) = &analyze.input {
            let before = if analyze.filters.is_empty() {
                String::new()
            } else {
                format!("{} | ", analyze.pipeline())
            };
            let hint = match &analyze.preview_error {
                Some(error) => format!("({error})"),
                None => "(Enter: keep, Esc: cancel)".to_string(),
            };
            typed_line(format!("{before}grep "), input.render(chrome::bar_text()), hint)
        } else if analyze.task.is_some() {
            format!("Running grep… {}", analyze.pipeline()).into_any_element()
        } else if let Some(error) = &analyze.error {
            format!("grep: {error}").into_any_element()
        } else if let Some(message) = &self.transient_message {
            message.clone().into_any_element()
        } else if analyze.filters.is_empty() {
            "/ grep (e.g. -i error, -v debug, -C 2 panic) · Enter open line · Esc back".into_any_element()
        } else {
            format!(
                "{}   (/ grep more, Backspace undo, c clear, Enter open line)",
                analyze.pipeline()
            )
            .into_any_element()
        };
        let middle_color = if analyze.error.is_some() && analyze.input.is_none() {
            chrome::error_text()
        } else {
            chrome::bar_text()
        };
        let matches = rows.iter().filter(|row| !row.context).count();
        let position = match analyze.selected_line() {
            Some(line) => format!("{matches} lines  {}:1", line + 1),
            None => format!("{matches} lines"),
        };
        bar.child(
            div()
                .flex_1()
                .truncate()
                .text_color(middle_color)
                .child(middle),
        )
        .child(div().flex_shrink_0().child(position))
    }
}

/// A line being typed in the status line: what it's for, the text with its
/// cursor, and a hint.
fn typed_line(label: String, input: impl IntoElement, hint: String) -> AnyElement {
    div()
        .flex()
        .items_center()
        .whitespace_nowrap()
        .child(div().flex_shrink_0().whitespace_nowrap().child(label))
        .child(input)
        .child(div().pl_3().child(hint))
        .into_any_element()
}

/// Opens `url` in the default browser.
pub(crate) fn open_in_browser(url: &str) {
    let program = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    match std::process::Command::new(program)
        .arg(url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    {
        // Waited for on the side, so it doesn't linger as a zombie.
        Ok(mut child) => drop(std::thread::spawn(move || child.wait())),
        Err(error) => log::warn!("could not open the browser: {error}"),
    }
}

/// How often the file's git version is read again.
const GIT_BASE_INTERVAL: std::time::Duration = std::time::Duration::from_secs(3);

/// How long typing must pause before the typed grep runs.
const PREVIEW_DELAY: std::time::Duration = std::time::Duration::from_millis(120);

/// Width of the git change marker at the left of the gutter.
/// (The mark is 3 px; the rest makes it easier to click.)
const MARKER_WIDTH: Pixels = px(7.0);

impl Render for EditorView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.row_height = window.pixel_snap(self.font.row_height());
        let origin = self.origin.clone();
        let area_width = self.area_width.clone();
        // The scrollbar needs the list's size from a layout: right after the
        // file appears there's none yet, so draw once more.
        // The same when the rows changed (Analyze mode on or off, a grep,
        // an edit): the bar would show the old ones until something redraws.
        let shown_list = match &self.analyze {
            Some(analyze) => Some(&analyze.scroll),
            None => Some(&self.scroll).filter(|_| self.diff_view.is_none()),
        };
        let rows = match (&self.analyze, &self.editor) {
            (Some(analyze), _) => (true, analyze.rows().len()),
            (None, Some(editor)) => (false, editor.buffer().line_count()),
            (None, None) => (false, 0),
        };
        let rows_changed = std::mem::replace(&mut self.drawn_rows, rows) != rows;
        if self.editor.is_some()
            && shown_list.is_some_and(|list| rows_changed || crate::scrollbar::visible_range(list).is_none())
        {
            window.request_animation_frame();
        }
        let mut root = div()
            .key_context(self.key_context())
            .track_focus(&self.focus_handle)
            .flex()
            .flex_col()
            .size_full()
            // No background: the pane has its own, lighter with the focus.
            .text_color(syntax_theme::text())
            .font_family(self.font.family.clone())
            .text_size(self.font.size)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_right_mouse_down))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.on_mouse_up(cx)),
            )
            .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _, _, cx| this.on_mouse_up(cx)))
            // Beside the text lines (those take their own middle clicks).
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    this.on_middle_mouse_down(None, event, window, cx);
                }),
            )
            .on_action(cx.listener(Self::save))
            .on_action(cx.listener(Self::toggle_diff))
            .on_action(cx.listener(Self::toggle_blame))
            .on_action(cx.listener(Self::show_line_change))
            .on_action(cx.listener(Self::toggle_analyze))
            .on_action(cx.listener(Self::toggle_whitespace))
            .on_action(cx.listener(Self::toggle_line_numbers))
            .on_action(cx.listener(Self::copy_file_path))
            .on_action(cx.listener(Self::copy_relative_file_path))
            .on_action(cx.listener(Self::open_on_remote))
            .on_action(cx.listener(Self::copy_remote_link))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::select_line))
            .on_action(cx.listener(Self::delete_line))
            .on_action(cx.listener(Self::toggle_comment))
            .on_action(cx.listener(Self::find_in_file))
            .on_action(cx.listener(Self::insert_date_time))
            .on_action(cx.listener(Self::find_next))
            .on_action(cx.listener(Self::find_previous))
            .on_action(cx.listener(Self::go_to_line));

        let body = if let Some(error) = &self.load_error {
            div()
                .p_2()
                .text_color(chrome::error_text())
                .child(error.clone())
                .into_any_element()
        } else if self.editor.is_none() {
            div()
                .p_2()
                .text_color(syntax_theme::line_number())
                .child("Loading…")
                .into_any_element()
        } else if let Some(analyze) = &self.analyze {
            let mut list = uniform_list(
                "analyze-rows",
                analyze.rows().len(),
                cx.processor(Self::render_analyze_rows),
            )
            .track_scroll(&analyze.scroll)
            .size_full();
            // A sideways swipe scrolls sideways (below), not down.
            list.style().restrict_scroll_to_axis = Some(true);
            list.into_any_element()
        } else if let Some(rows) = &self.diff_view {
            uniform_list(
                "diff-rows",
                rows.len(),
                cx.processor(Self::render_diff_rows),
            )
            .size_full()
            .into_any_element()
        } else {
            self.make_room();
            let line_count = self.editor.as_ref().map_or(0, |e| e.buffer().line_count()) + self.rows().extra();
            let mut list = uniform_list("editor-lines", line_count, cx.processor(Self::render_lines))
                .track_scroll(&self.scroll)
                .size_full();
            // A sideways swipe scrolls sideways (below), not down.
            list.style().restrict_scroll_to_axis = Some(true);
            list.into_any_element()
        };

        // The sideways scroll: how wide the text is, and how much shows.
        let metrics = CellMetrics::measure(&self.font, window);
        self.cell_width = f32::from(metrics.width);
        let gutter = self.gutter_width(metrics);
        let sideways = self.editor.is_some() && self.analyze.is_none() && self.diff_view.is_none();
        if sideways {
            let columns = self.widest.get().1 + 2;
            let viewport = self.area_width.get() - f32::from(gutter) - crate::scrollbar::WIDTH;
            self.hscroll.set_sizes(viewport, columns as f32 * self.cell_width);
        } else if let Some(analyze) = &mut self.analyze {
            let rows = analyze.rows();
            let measured = (rows.as_ptr() as usize, rows.len());
            let widest = match analyze.widest {
                Some((at, count, widest)) if (at, count) == measured => widest,
                _ => {
                    let widest = rows.iter().map(|row| analyze::display_width(&row.text)).max().unwrap_or(0);
                    analyze.widest = Some((measured.0, measured.1, widest));
                    widest
                }
            };
            let viewport = self.area_width.get() - f32::from(self.analyze_gutter_width(metrics)) - crate::scrollbar::WIDTH;
            self.hscroll.set_sizes(viewport, (widest + 2) as f32 * self.cell_width);
        } else {
            self.hscroll.set_sizes(0.0, 0.0);
        }
        let hscrollbar = if sideways {
            crate::scrollbar::horizontal_scrollbar("editor-hscrollbar", &self.hscroll, gutter, px(crate::scrollbar::WIDTH))
        } else if self.analyze.is_some() {
            let gutter = self.analyze_gutter_width(metrics);
            crate::scrollbar::horizontal_scrollbar("analyze-hscrollbar", &self.hscroll, gutter, px(crate::scrollbar::WIDTH))
        } else {
            None
        };

        // The scrollbar: where you are in the file, with the changed lines
        // and the cursor marked; drag it, or click the track to jump.
        let scrollbar = if self.analyze.is_some() {
            let analyze = self.analyze.as_ref().expect("checked");
            crate::scrollbar::scrollbar("analyze-scrollbar", &analyze.scroll, &self.scrollbar_grab, Vec::new())
        } else if self.diff_view.is_none() {
            crate::scrollbar::scrollbar("editor-scrollbar", &self.scroll, &self.scrollbar_grab, self.scrollbar_marks())
        } else {
            None
        };
        root = root.children(self.render_conflict(cx));
        root = root.child(
            div()
                .relative()
                .flex_1()
                .min_h_0()
                // Records where the text area is, for mouse clicks.
                .child(
                    canvas(
                        move |bounds, _, _| {
                            origin.set(bounds.origin);
                            area_width.set(f32::from(bounds.size.width));
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .size_full(),
                )
                // Sideways: a touchpad swipe, or Shift + the wheel.
                .on_scroll(cx.listener(|this, event: &gpui::ScrollEvent, window, cx| {
                    let delta = event.delta.pixel_delta(window.line_height()).x;
                    if delta != px(0.0) {
                        let before = this.hscroll.offset();
                        this.hscroll.scroll_by(-f32::from(delta));
                        if this.hscroll.offset() != before {
                            cx.notify();
                        }
                    }
                }))
                .child(body)
                .children(self.render_change_buttons(cx))
                .children(scrollbar)
                .children(hscrollbar),
        );
        let ask = self.render_ask(window, cx);
        root.child(self.render_status_line()).children(ask)
    }
}

/// Turns a laid-out line into GPU text with its colours.
fn styled_text(layout: &DisplayLine) -> StyledText {
    let highlights: Vec<_> = layout
        .segments
        .iter()
        .map(|segment| {
            let color: Option<Rgba> = if segment.under_cursor {
                Some(chrome::window_background())
            } else if segment.whitespace {
                Some(syntax_theme::whitespace())
            } else {
                segment.kind.map(syntax_theme::color)
            };
            let style = HighlightStyle {
                color: color.map(Into::into),
                background_color: segment.selected.then(|| syntax_theme::selection().into()),
                ..HighlightStyle::default()
            };
            (segment.range.clone(), style)
        })
        .collect();
    StyledText::new(layout.text.clone()).with_highlights(highlights)
}

/// macOS's Cmd+arrows in VS Code mode, as the keys they stand for:
/// Cmd+Left/Right = Home/End, Cmd+Up/Down = start/end of the file.
/// Shift still selects.
fn platform_arrow(keystroke: &gpui::Keystroke) -> Option<KeyPress> {
    let press = match keystroke.key.as_str() {
        "left" => KeyPress::plain(Key::Home),
        "right" => KeyPress::plain(Key::End),
        "up" => KeyPress::ctrl(Key::Home),
        "down" => KeyPress::ctrl(Key::End),
        _ => return None,
    };
    Some(if keystroke.modifiers.shift {
        press.shifted()
    } else {
        press
    })
}

/// Translates a GPUI keystroke into an editor key press.
fn to_key_press(keystroke: &gpui::Keystroke) -> Option<KeyPress> {
    let ctrl = keystroke.modifiers.control;
    let key = match keystroke.key.as_str() {
        "enter" => Key::Enter,
        "escape" => Key::Escape,
        "backspace" => Key::Backspace,
        "delete" => Key::Delete,
        "tab" => Key::Tab,
        "left" => Key::Left,
        "right" => Key::Right,
        "up" => Key::Up,
        "down" => Key::Down,
        "home" => Key::Home,
        "end" => Key::End,
        "pageup" => Key::PageUp,
        "pagedown" => Key::PageDown,
        "space" => Key::Char(' '),
        key => {
            // With Ctrl, use the key itself (no character is typed); else
            // the typed character, which accounts for Shift and the layout.
            let text = if ctrl {
                Some(key)
            } else {
                keystroke.key_char.as_deref()
            };
            let mut chars = text?.chars();
            let ch = chars.next()?;
            if chars.next().is_some() {
                return None;
            }
            Key::Char(ch)
        }
    };
    Some(KeyPress {
        key,
        ctrl,
        shift: keystroke.modifiers.shift,
        alt: keystroke.modifiers.alt,
    })
}

/// Status line colour for each mode.
fn mode_color(mode: Mode) -> Rgba {
    match mode {
        Mode::Normal => chrome::accent(),
        Mode::Insert => syntax_theme::added(),
        Mode::Visual | Mode::VisualLine => syntax_theme::color(nt_syntax::HighlightKind::Keyword),
        Mode::CommandLine(_) => syntax_theme::color(nt_syntax::HighlightKind::Number),
    }
}
