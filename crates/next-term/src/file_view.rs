//! A read-only pane showing a file's contents.
//!
//! The file is read on a background thread (so opening a big file never
//! freezes the window) and shown with line numbers. Only the lines on
//! screen are built each frame (GPUI's `uniform_list`), so scrolling stays
//! smooth even in files with hundreds of thousands of lines.
//!
//! Keys (Vim-style), while the viewer has focus:
//! - `j` / `k` (or ↓ / ↑): move the current line;
//! - Ctrl+D / Ctrl+U: half a screen down / up;
//! - Ctrl+F / Ctrl+B (or PageDown / PageUp): a screen down / up;
//! - `g g` / `G`: first / last line.
//!
//! Editing and syntax highlighting arrive with the editor (milestone M3).

use std::path::PathBuf;

use gpui::{
    App, Context, EventEmitter, FocusHandle, Focusable, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, Render, Rgba, ScrollStrategy, StatefulInteractiveElement as _,
    Styled as _, Task, UniformListScrollHandle, Window, div, rgb, uniform_list,
};
use nt_project::TextFile;

use crate::actions::{
    GoToBottom, GoToTop, HalfPageDown, HalfPageUp, LineDown, LineUp, PageDown, PageUp,
};
use crate::chrome;
use crate::font::FontSettings;

/// Colour of line numbers.
fn line_number_color() -> Rgba {
    rgb(0x6c7086)
}

/// Text colour.
fn text_color() -> Rgba {
    rgb(0xcdd6f4)
}

/// Background of the current line.
fn current_line_color() -> Rgba {
    rgb(0x2a2b3d)
}

/// What a file viewer tells its owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileViewEvent {
    /// The user clicked into this pane.
    Focused,
}

/// Where the file's contents are at.
enum Content {
    /// Being read in the background.
    Loading,
    /// Ready to show.
    Loaded(TextFile),
    /// Couldn't be shown; the message says why.
    Failed(String),
}

/// A read-only file viewer pane.
pub struct FileView {
    /// The file being shown.
    path: PathBuf,
    /// Short name for the pane's title bar (path relative to the project).
    title: String,
    /// The file's lines, once read.
    content: Content,
    /// The current line (0-based), highlighted and moved with j/k.
    cursor: usize,
    /// Keyboard focus for this view.
    focus_handle: FocusHandle,
    /// Lets us scroll the current line into view.
    scroll: UniformListScrollHandle,
    /// Font for the file's text.
    font: FontSettings,
    /// The background read; dropping it (e.g. when opening another file)
    /// cancels it.
    _load_task: Task<()>,
}

impl EventEmitter<FileViewEvent> for FileView {}

impl Focusable for FileView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl FileView {
    /// A viewer for `path`, which starts reading it right away.
    pub fn new(path: PathBuf, title: String, font: FontSettings, cx: &mut Context<Self>) -> Self {
        Self {
            _load_task: Self::load(path.clone(), cx),
            path,
            title,
            content: Content::Loading,
            cursor: 0,
            focus_handle: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
            font,
        }
    }

    /// Shows a different file in this viewer.
    pub fn open(&mut self, path: PathBuf, title: String, cx: &mut Context<Self>) {
        if path == self.path {
            return;
        }
        self._load_task = Self::load(path.clone(), cx);
        self.path = path;
        self.title = title;
        self.content = Content::Loading;
        self.cursor = 0;
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    /// The title for the pane's title bar.
    pub fn title(&self) -> &str {
        &self.title
    }

    /// Reads `path` on a background thread, then shows the result.
    fn load(path: PathBuf, cx: &mut Context<Self>) -> Task<()> {
        let read = cx
            .background_executor()
            .spawn(async move { TextFile::load(&path) });
        cx.spawn(async move |this, cx| {
            let result = read.await;
            // Fails only if the viewer was closed meanwhile; nothing to do then.
            let _ = this.update(cx, |view, cx| {
                view.content = match result {
                    Ok(file) => Content::Loaded(file),
                    Err(error) => Content::Failed(format!("{error:#}")),
                };
                cx.notify();
            });
        })
    }

    /// Number of lines in the file (0 until it's read).
    fn line_count(&self) -> usize {
        match &self.content {
            Content::Loaded(file) => file.lines.len(),
            _ => 0,
        }
    }

    /// Roughly how many lines fit on screen, for page-sized moves.
    fn lines_per_screen(&self, window: &Window) -> usize {
        let height = f32::from(window.viewport_size().height);
        (height / f32::from(self.font.row_height())).max(1.0) as usize
    }

    /// Moves the current line by `delta` lines and keeps it in view.
    fn move_cursor(&mut self, delta: isize, cx: &mut Context<Self>) {
        let last = self.line_count().saturating_sub(1);
        self.cursor = self.cursor.saturating_add_signed(delta).min(last);
        self.scroll
            .scroll_to_item(self.cursor, ScrollStrategy::Nearest);
        cx.notify();
    }

    // ----- Action handlers --------------------------------------------------

    fn line_down(&mut self, _: &LineDown, _: &mut Window, cx: &mut Context<Self>) {
        self.move_cursor(1, cx);
    }

    fn line_up(&mut self, _: &LineUp, _: &mut Window, cx: &mut Context<Self>) {
        self.move_cursor(-1, cx);
    }

    fn half_page_down(&mut self, _: &HalfPageDown, window: &mut Window, cx: &mut Context<Self>) {
        self.move_cursor((self.lines_per_screen(window) / 2) as isize, cx);
    }

    fn half_page_up(&mut self, _: &HalfPageUp, window: &mut Window, cx: &mut Context<Self>) {
        self.move_cursor(-((self.lines_per_screen(window) / 2) as isize), cx);
    }

    fn page_down(&mut self, _: &PageDown, window: &mut Window, cx: &mut Context<Self>) {
        self.move_cursor(self.lines_per_screen(window) as isize, cx);
    }

    fn page_up(&mut self, _: &PageUp, window: &mut Window, cx: &mut Context<Self>) {
        self.move_cursor(-(self.lines_per_screen(window) as isize), cx);
    }

    fn go_to_top(&mut self, _: &GoToTop, _: &mut Window, cx: &mut Context<Self>) {
        self.move_cursor(isize::MIN, cx);
    }

    fn go_to_bottom(&mut self, _: &GoToBottom, _: &mut Window, cx: &mut Context<Self>) {
        self.move_cursor(isize::MAX, cx);
    }

    // ----- Rendering --------------------------------------------------------

    /// Builds the lines in `range` (only the visible ones are requested).
    fn render_lines(
        &mut self,
        range: std::ops::Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let Content::Loaded(file) = &self.content else {
            return Vec::new();
        };
        let is_focused = self.focus_handle.is_focused(window);
        // Pad line numbers to the width of the largest one so text lines up.
        let number_width = file.lines.len().to_string().len();

        range
            .filter_map(|index| file.lines.get(index).map(|line| (index, line)))
            .map(|(index, line)| {
                let is_current = is_focused && index == self.cursor;
                let mut row = div()
                    .id(("line", index))
                    .flex()
                    .h(self.font.row_height())
                    .whitespace_nowrap()
                    .child(
                        div()
                            .flex_shrink_0()
                            .px_2()
                            .text_color(line_number_color())
                            .child(format!("{:>number_width$}", index + 1)),
                    )
                    .child(div().text_color(text_color()).child(line.clone()))
                    // Clicking a line makes it the current one.
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.cursor = index;
                        cx.notify();
                    }));
                if is_current {
                    row = row.bg(current_line_color());
                }
                row.into_any_element()
            })
            .collect()
    }
}

impl Render for FileView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = div()
            .key_context("FileView")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(chrome::window_background())
            .font_family(self.font.family.clone())
            .text_size(self.font.size)
            .on_action(cx.listener(Self::line_down))
            .on_action(cx.listener(Self::line_up))
            .on_action(cx.listener(Self::half_page_down))
            .on_action(cx.listener(Self::half_page_up))
            .on_action(cx.listener(Self::page_down))
            .on_action(cx.listener(Self::page_up))
            .on_action(cx.listener(Self::go_to_top))
            .on_action(cx.listener(Self::go_to_bottom))
            // Clicking anywhere focuses this pane.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    cx.emit(FileViewEvent::Focused);
                }),
            );

        match &self.content {
            Content::Loading => view.child(
                div()
                    .p_2()
                    .text_color(line_number_color())
                    .child("Loading…"),
            ),
            Content::Failed(error) => view.child(
                div()
                    .p_2()
                    .text_color(chrome::error_text())
                    .child(error.clone()),
            ),
            Content::Loaded(_) => view.child(
                uniform_list(
                    "file-lines",
                    self.line_count(),
                    cx.processor(Self::render_lines),
                )
                .track_scroll(&self.scroll)
                .size_full(),
            ),
        }
    }
}
