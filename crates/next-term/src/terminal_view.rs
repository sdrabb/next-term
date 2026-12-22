//! A pane that shows one terminal session.
//!
//! `TerminalView` connects a [`Terminal`] (from the `nt-terminal` crate) to
//! the UI:
//! - **Output:** a background task waits for [`TerminalEvent`]s and asks GPUI
//!   to redraw; each frame takes a [`Snapshot`](nt_terminal::Snapshot) of the
//!   screen and hands it to [`terminal_paint`](crate::terminal_paint).
//! - **Input:** key presses are translated into a framework-neutral
//!   [`KeyInput`] and encoded into bytes for the program.
//! - **Mouse:** click and drag selects text (double click: words, triple
//!   click: lines); the wheel and the scrollbar scroll the history.
//! - **Size:** while painting we know how many pixels the pane has, so we
//!   work out how many rows and columns fit and resize the terminal.
//!
//! The view reports to its owner (the workspace) by emitting
//! [`TerminalViewEvent`]s: title changes, focus, exit, and, while
//! broadcasting, the input it received so the workspace can copy it to the
//! other terminals.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, AppContext as _, ClipboardItem, ContentMask, Context, Entity, EventEmitter, ExternalPaths, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, Point, Render, ScrollEvent,
    Styled as _, Task, Window, canvas, div, point, px,
};
use nt_config::Config;
use nt_terminal::{
    CellPosition, KeyInput, SelectionKind, Terminal, TerminalEvent, TerminalEvents, TerminalOptions,
};

use crate::actions::{
    ClearScrollback, Copy, DecreaseFontSize, IncreaseFontSize, Paste, ResetFontSize, ResetTerminal,
    ScrollPageDown, ScrollPageUp, ToggleLongLines,
};
use crate::font::{CellMetrics, FontSettings};
use crate::scrollbar::{self, HScroll, LineBar};
use crate::terminal_paint;

/// Smallest font size the zoom shortcuts go down to.
const MIN_FONT_SIZE: f32 = 6.0;
/// Largest font size the zoom shortcuts go up to.
const MAX_FONT_SIZE: f32 = 72.0;

/// Columns of a terminal that doesn't wrap long lines. Every line of the
/// history takes memory for all of them (24 bytes each), so not "endless".
const LONG_LINE_COLUMNS: u16 = 300;

/// Space around the text, so that it doesn't touch the pane's edges.
const PADDING: Pixels = px(10.0);
const PADDING_TOP: Pixels = px(2.0);
const PADDING_BOTTOM: Pixels = px(6.0);

/// Events a terminal pane reports to whoever owns it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalViewEvent {
    /// The program changed the title; read it with [`TerminalView::title`].
    TitleChanged,
    /// The user clicked into this pane.
    Focused,
    /// While broadcasting: bytes typed into this pane, for the others.
    BroadcastInput(Vec<u8>),
    /// While broadcasting: text pasted into this pane, for the others.
    BroadcastPaste(String),
    /// The program exited; the pane has nothing more to show.
    Exited,
    /// The program rang the bell: AI agents do when they wait for you.
    Bell,
    /// Right click: show the pane's menu at this window position.
    ContextMenu(Point<Pixels>),
    /// Ctrl+click on a file's name: open it.
    OpenFile(nt_syntax::FileRef),
}

/// How long a new shell gets to start before a resume command is typed
/// into it (some shells drop input typed while they initialise).
const RESUME_DELAY: Duration = Duration::from_millis(700);

/// A pane showing one terminal session.
pub struct TerminalView {
    /// The session. Shared (`Arc`) because the paint code, which runs
    /// outside of this view, needs it to resize the terminal.
    terminal: Arc<Terminal>,
    /// Lets GPUI know whether this pane has keyboard focus.
    focus_handle: FocusHandle,
    /// Font used to draw the grid. The size changes with zoom shortcuts.
    font: FontSettings,
    /// The configured font size, restored by "reset font size".
    default_font_size: Pixels,
    /// Title set by the program, if any.
    title: Option<String>,
    /// The name the user gave it, shown instead of `title`.
    custom_title: Option<String>,
    /// Whether Option/Alt acts as Meta (see `nt_config::TerminalConfig`).
    option_as_meta: bool,
    /// Colour log lines in the output (see [`crate::terminal_logs`]).
    highlight_logs: bool,
    /// When true, input is also reported as `BroadcastInput` events.
    broadcasting: bool,
    /// True while the left mouse button is held after starting a selection.
    selecting: bool,
    /// Top-left corner of the character grid in window coordinates, as of
    /// the last frame. Written by the paint code, read to turn mouse
    /// positions into cells. `Rc<Cell<..>>` lets both sides share it.
    grid_origin: Rc<Cell<Point<Pixels>>>,
    /// Trackpads scroll by fractions of a line; we keep the remainder so
    /// slow scrolling still moves eventually.
    pending_scroll_lines: f32,
    /// The history's scrollbar.
    line_bar: LineBar,
    /// Long lines aren't wrapped: the terminal is [`LONG_LINE_COLUMNS`]
    /// wide, and scrolls sideways.
    long_lines: bool,
    hscroll: HScroll,
    /// Width of the visible part, as of the last frame.
    area_width: Rc<Cell<f32>>,
    /// Keep the cursor in view sideways: from a key press until the user
    /// scrolls away, which shows as the offset not being the one set here.
    follow_cursor: Option<f32>,
    /// The task forwarding terminal events to this view. Dropping the view
    /// drops the task, which stops it.
    _event_task: Task<()>,
}

impl EventEmitter<TerminalViewEvent> for TerminalView {}

impl Focusable for TerminalView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl TerminalView {
    /// Starts the user's shell (or the configured program) in
    /// `working_directory` and returns a view showing it. `resume`, if
    /// given, is typed into the shell once it's up (to restart an agent).
    pub fn spawn(
        config: &Config,
        working_directory: &Path,
        resume: Option<String>,
        cx: &mut App,
    ) -> anyhow::Result<Entity<Self>> {
        let options = TerminalOptions {
            program: config.terminal.shell.clone(),
            args: config.terminal.shell_args.clone(),
            working_directory: Some(working_directory.to_path_buf()),
            scrollback_lines: config.terminal.scrollback_lines,
            theme: crate::theme::terminal_theme(),
            // The real size is set on the first frame, once the pane is laid out.
            size: Default::default(),
        };
        let (terminal, events) = Terminal::spawn(options)?;

        let font = FontSettings::from_config(config);
        let option_as_meta = config.terminal.option_as_meta;

        let terminal = Arc::new(terminal);
        if let Some(command) = resume {
            let terminal = terminal.clone();
            let timer = cx.background_executor().timer(RESUME_DELAY);
            cx.foreground_executor()
                .spawn(async move {
                    timer.await;
                    terminal.write(format!("{command}\r").into_bytes());
                })
                .detach();
        }

        Ok(cx.new(|cx| Self {
            terminal,
            focus_handle: cx.focus_handle(),
            default_font_size: font.size,
            font,
            title: None,
            custom_title: None,
            option_as_meta,
            highlight_logs: config.terminal.highlight_logs,
            broadcasting: false,
            selecting: false,
            grid_origin: Rc::new(Cell::new(point(px(0.0), px(0.0)))),
            pending_scroll_lines: 0.0,
            line_bar: LineBar::default(),
            long_lines: false,
            hscroll: HScroll::default(),
            area_width: Rc::new(Cell::new(0.0)),
            follow_cursor: None,
            _event_task: Self::forward_events(events, cx),
        }))
    }

    /// The name the user gave the terminal, or else the title the program
    /// set, if any.
    pub fn title(&self) -> Option<&str> {
        self.custom_title.as_deref().or(self.title.as_deref())
    }

    /// The name the user gave the terminal, if any.
    pub fn custom_title(&self) -> Option<&str> {
        self.custom_title.as_deref()
    }

    /// Names the terminal; `None` or a blank name goes back to the
    /// program's title.
    pub fn set_custom_title(&mut self, title: Option<&str>, cx: &mut Context<Self>) {
        self.custom_title = title.map(str::trim).filter(|title| !title.is_empty()).map(Into::into);
        cx.emit(TerminalViewEvent::TitleChanged);
    }

    /// Turns broadcasting on or off for this pane (see
    /// [`TerminalViewEvent::BroadcastInput`]).
    pub fn set_broadcasting(&mut self, broadcasting: bool) {
        self.broadcasting = broadcasting;
    }

    /// Sends bytes to the program, as if typed. Used for broadcast input
    /// coming from another pane.
    pub fn write_input(&self, bytes: Vec<u8>) {
        self.terminal.write(bytes);
    }

    /// The command line of the program in the foreground, if it isn't the
    /// shell (e.g. an AI agent), for saving the session.
    pub fn foreground_command(&self) -> Option<Vec<String>> {
        self.terminal.foreground_command()
    }

    /// Switches to the active theme's colours.
    pub fn apply_theme(&self, cx: &mut Context<Self>) {
        self.terminal.set_theme(crate::theme::terminal_theme());
        cx.notify();
    }

    /// The folder the terminal is in (follows `cd`), if the system says.
    pub fn working_directory(&self) -> Option<PathBuf> {
        self.terminal.working_directory()
    }

    /// Pastes text into the program. Used for broadcast pastes.
    pub fn paste_text(&self, text: &str) {
        self.terminal.paste(text);
    }

    /// The text on screen, row by row.
    pub fn screen_text(&self) -> String {
        let screen = self.terminal.snapshot();
        let mut text = String::new();
        for row in 0..screen.rows {
            text.extend(screen.row(row).iter().map(|cell| cell.ch));
            text.push('\n');
        }
        text
    }

    /// The selected text, if any.
    pub fn selected_text(&self) -> Option<String> {
        self.terminal.selection_text()
    }

    /// Whether the program takes pasted text as such, rather than as keys
    /// (where each line break would be Enter).
    pub fn accepts_paste(&self) -> bool {
        self.terminal.accepts_paste()
    }

    /// Starts a task that waits for terminal events and applies them to the
    /// view.
    ///
    /// A busy program can produce thousands of "redraw" events per second.
    /// We take everything that's queued at once and handle it as one batch,
    /// so we redraw at most once per batch rather than once per event.
    fn forward_events(mut events: TerminalEvents, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            while let Some(first) = events.next().await {
                let mut batch = vec![first];
                while let Ok(event) = events.try_recv() {
                    batch.push(event);
                }
                // Fails only if the view was closed; then we stop.
                if this
                    .update(cx, |view, cx| view.handle_events(batch, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
    }

    /// Applies a batch of terminal events.
    fn handle_events(&mut self, events: Vec<TerminalEvent>, cx: &mut Context<Self>) {
        let mut needs_redraw = false;
        for event in events {
            match event {
                TerminalEvent::Redraw => needs_redraw = true,
                TerminalEvent::TitleChanged(title) => {
                    self.title = title;
                    cx.emit(TerminalViewEvent::TitleChanged);
                }
                TerminalEvent::Bell => cx.emit(TerminalViewEvent::Bell),
                TerminalEvent::CopyToClipboard(text) => {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                }
                TerminalEvent::Exited => cx.emit(TerminalViewEvent::Exited),
            }
        }
        if needs_redraw {
            cx.notify();
        }
    }

    // ----- Keyboard -------------------------------------------------------

    /// Sends a key press to the program.
    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        // Cmd (macOS) / Super (Linux) combinations are app shortcuts, never
        // terminal input. Unbound ones are simply ignored.
        if keystroke.modifiers.platform {
            return;
        }
        let input = KeyInput {
            key: &keystroke.key,
            text: keystroke.key_char.as_deref(),
            ctrl: keystroke.modifiers.control,
            alt: keystroke.modifiers.alt,
            shift: keystroke.modifiers.shift,
        };
        let modes = self.terminal.key_modes(self.option_as_meta);
        let Some(bytes) = nt_terminal::encode_key(&input, modes) else {
            return;
        };

        self.follow_cursor = Some(self.hscroll.offset());
        // Typing replaces the selection highlight, as in other terminals.
        self.terminal.clear_selection();
        if self.broadcasting {
            cx.emit(TerminalViewEvent::BroadcastInput(bytes.clone()));
        }
        self.terminal.write(bytes);
        // We handled the key: don't let anything else act on it.
        cx.stop_propagation();
    }

    // ----- Clipboard --------------------------------------------------------

    /// Copies the selected text to the clipboard.
    fn copy(&mut self, _: &Copy, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = self.terminal.selection_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    /// Pastes the clipboard's text into the terminal.
    fn paste(&mut self, _: &Paste, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.paste_typed(text, cx);
        }
    }

    /// Pastes as if typed here: into every terminal when broadcasting.
    fn paste_typed(&mut self, text: String, cx: &mut Context<Self>) {
        self.follow_cursor = Some(self.hscroll.offset());
        if self.broadcasting {
            cx.emit(TerminalViewEvent::BroadcastPaste(text.clone()));
        }
        self.terminal.paste(&text);
    }

    // ----- Font size --------------------------------------------------------

    fn increase_font_size(&mut self, _: &IncreaseFontSize, _: &mut Window, cx: &mut Context<Self>) {
        self.set_font_size(self.font.size + px(1.0), cx);
    }

    fn decrease_font_size(&mut self, _: &DecreaseFontSize, _: &mut Window, cx: &mut Context<Self>) {
        self.set_font_size(self.font.size - px(1.0), cx);
    }

    fn clear_scrollback(&mut self, _: &ClearScrollback, _: &mut Window, cx: &mut Context<Self>) {
        self.terminal.clear_history();
        cx.notify();
    }

    fn reset_terminal(&mut self, _: &ResetTerminal, _: &mut Window, cx: &mut Context<Self>) {
        self.terminal.reset();
        cx.notify();
    }

    /// Whether long lines are kept whole instead of wrapped.
    pub fn keeps_long_lines(&self) -> bool {
        self.long_lines
    }

    fn toggle_long_lines(&mut self, _: &ToggleLongLines, _: &mut Window, cx: &mut Context<Self>) {
        self.long_lines = !self.long_lines;
        self.follow_cursor = Some(self.hscroll.offset());
        cx.notify();
    }

    /// Right click: focus this pane and ask the workspace for its menu.
    fn on_right_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        cx.emit(TerminalViewEvent::Focused);
        cx.emit(TerminalViewEvent::ContextMenu(event.position));
        cx.stop_propagation();
    }

    fn reset_font_size(&mut self, _: &ResetFontSize, _: &mut Window, cx: &mut Context<Self>) {
        self.set_font_size(self.default_font_size, cx);
    }

    /// Changes the font size. The grid is re-measured on the next frame,
    /// which also resizes the terminal to the new number of cells.
    fn set_font_size(&mut self, size: Pixels, cx: &mut Context<Self>) {
        self.font.size = px(f32::from(size).clamp(MIN_FONT_SIZE, MAX_FONT_SIZE));
        cx.notify();
    }

    // ----- Scrolling --------------------------------------------------------

    /// Scrolls the history up by one screen.
    fn scroll_page_up(&mut self, _: &ScrollPageUp, _window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.terminal.size().rows as i32;
        self.terminal.scroll(rows);
        cx.notify();
    }

    /// Scrolls the history down by one screen.
    fn scroll_page_down(&mut self, _: &ScrollPageDown, _: &mut Window, cx: &mut Context<Self>) {
        let rows = self.terminal.size().rows as i32;
        self.terminal.scroll(-rows);
        cx.notify();
    }

    /// Mouse wheel / trackpad scrolling.
    ///
    /// In the normal screen this scrolls the history. Full-screen programs
    /// (vim, less, htop) use the "alternate screen", which has no history;
    /// there we send arrow keys instead, which is what users expect.
    fn on_scroll(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let metrics = CellMetrics::measure(&self.font, window);
        // Sideways (Shift + wheel, or a touchpad): only does something
        // when long lines aren't wrapped.
        let delta_x = f32::from(event.delta.pixel_delta(metrics.height).x);
        if delta_x != 0.0 {
            let before = self.hscroll.offset();
            self.hscroll.scroll_by(-delta_x);
            if self.hscroll.offset() != before {
                cx.notify();
            }
        }
        let delta_y = event.delta.pixel_delta(metrics.height).y;
        self.pending_scroll_lines += f32::from(delta_y) / f32::from(metrics.height);

        // Only whole lines can be scrolled; keep the fraction for next time.
        let lines = self.pending_scroll_lines.trunc() as i32;
        if lines == 0 {
            return;
        }
        self.pending_scroll_lines -= lines as f32;

        if self.terminal.is_alternate_screen() {
            // Positive `lines` means "scroll up", i.e. the Up arrow.
            let arrow: &[u8] = if lines > 0 { b"\x1b[A" } else { b"\x1b[B" };
            self.terminal
                .write(arrow.repeat(lines.unsigned_abs() as usize));
        } else {
            self.terminal.scroll(lines);
            cx.notify();
        }
    }

    // ----- Mouse selection --------------------------------------------------

    /// Mouse button pressed: focus this pane and start a selection.
    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        cx.emit(TerminalViewEvent::Focused);

        // Ctrl+click (Cmd+click on macOS) on a link opens it.
        let position = self.cell_at(event.position, window);
        if event.modifiers.secondary(cx)
            && event.click_count == 1
            && let Some(link) = self.terminal.link_at(position, nt_syntax::link_at)
        {
            // An agent's link to a file is for the editor.
            match link.strip_prefix("file://").and_then(|rest| rest.find('/').map(|slash| rest[slash..].to_string())) {
                Some(path) => {
                    let (path, line) = match path.split_once('#') {
                        Some((path, place)) => (path.to_string(), place.trim_start_matches('L').parse().ok()),
                        None => (path, None),
                    };
                    cx.emit(TerminalViewEvent::OpenFile(nt_syntax::FileRef { path, line, column: None }));
                }
                None => crate::editor_view::open_in_browser(&link),
            }
            return;
        }
        // Or on a file's name, in an error message or an agent's answer.
        if event.modifiers.secondary(cx)
            && event.click_count == 1
            && let Some((line, index)) = self.terminal.line_at(position)
            && let Some(file) = nt_syntax::file_ref_at(&line, index)
        {
            return cx.emit(TerminalViewEvent::OpenFile(file));
        }

        let kind = match event.click_count {
            2 => SelectionKind::Word,
            3.. => SelectionKind::Line,
            _ => SelectionKind::Simple,
        };
        self.terminal.start_selection(position, kind);
        self.selecting = true;
        cx.notify();
    }

    /// Mouse moved: extend the selection while the button is held.
    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.selecting || event.pressed_button != Some(MouseButton::Left) {
            return;
        }
        let position = self.cell_at(event.position, window);
        self.terminal.update_selection(position);
        cx.notify();
    }

    /// Mouse button released (here or outside the pane): the selection is
    /// complete, and a middle click pastes it.
    fn on_mouse_up(&mut self, _: &MouseUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.selecting) {
            crate::primary::set(self.terminal.selection_text(), cx);
        }
    }

    /// Middle click: focus this pane and paste the text selected last.
    fn on_middle_mouse_down(&mut self, _: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        cx.emit(TerminalViewEvent::Focused);
        if let Some(text) = crate::primary::get(cx) {
            self.paste_typed(text, cx);
        }
        cx.stop_propagation();
    }

    /// Files dropped here: focus this pane and paste their paths.
    fn on_files_dropped(&mut self, files: &ExternalPaths, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        cx.emit(TerminalViewEvent::Focused);
        if !files.paths().is_empty() {
            self.paste_typed(crate::dropped::as_arguments(files.paths()), cx);
        }
    }

    /// The cell under a point in window coordinates.
    fn cell_at(&self, position: Point<Pixels>, window: &Window) -> CellPosition {
        let metrics = CellMetrics::measure(&self.font, window);
        let origin = self.grid_origin.get();
        let x = f32::from(position.x - origin.x).max(0.0) / f32::from(metrics.width);
        let y = f32::from(position.y - origin.y).max(0.0) / f32::from(metrics.height);
        let size = self.terminal.size();
        CellPosition {
            row: (y as usize).min(size.rows.saturating_sub(1) as usize),
            column: x as usize,
            right_half: x.fract() >= 0.5,
        }
    }
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut snapshot = self.terminal.snapshot();
        if self.highlight_logs {
            crate::terminal_logs::highlight(&mut snapshot);
        }
        let is_focused = self.focus_handle.is_focused(window);
        // The pane draws the theme's background (lighter with the focus);
        // a program that set its own gets that one.
        let own_background = (snapshot.background != crate::theme::terminal_theme().background)
            .then(|| terminal_paint::to_hsla(snapshot.background));

        // Full-screen programs (vim, less) lay themselves out for the width
        // they're told: they always get the visible one.
        let long_lines = self.long_lines && !self.terminal.is_alternate_screen();
        let bottom = px(if long_lines { scrollbar::HEIGHT } else { 0.0 });
        if long_lines {
            let width = f32::from(CellMetrics::measure(&self.font, window).width);
            let viewport = self.area_width.get();
            let offset = self.hscroll.offset();
            // As wide as the longest line on screen, but never so little
            // that new output would move the view.
            let content = (snapshot.used_columns() as f32 * width).max(snapshot.cursor.map_or(0.0, |cursor| (cursor.column + 1) as f32 * width));
            let content = if offset > 0.0 { content.max(offset + viewport) } else { content };
            self.hscroll.set_sizes(viewport, content);
            if self.follow_cursor.is_some_and(|set| (set - offset).abs() > 0.5) {
                self.follow_cursor = None;
            }
            if self.follow_cursor.is_some() {
                if let Some(cursor) = snapshot.cursor {
                    self.hscroll.reveal(cursor.column as f32 * width, width, width * 4.0);
                }
                self.follow_cursor = Some(self.hscroll.offset());
            }
        } else {
            self.hscroll.set_sizes(0.0, 0.0);
            self.follow_cursor = self.follow_cursor.map(|_| 0.0);
        }
        let shift = px(self.hscroll.offset());
        let area_width = self.area_width.clone();
        let line_bar = self.line_bar.clone();

        let history = snapshot.history;
        let scrolled = self.terminal.clone();
        let vertical_bar = scrollbar::line_scrollbar(
            "terminal-scrollbar",
            &self.line_bar,
            snapshot.rows,
            history,
            history.saturating_sub(snapshot.scrolled_up),
            bottom,
            move |above| scrolled.scroll_to(history.saturating_sub(above)),
        );
        let horizontal_bar =
            scrollbar::horizontal_scrollbar("terminal-hscrollbar", &self.hscroll, px(0.0), px(scrollbar::WIDTH));

        // Values moved into the paint closures below.
        let terminal = self.terminal.clone();
        let font = self.font.clone();
        let grid_origin = self.grid_origin.clone();

        div()
            .key_context("Terminal")
            .track_focus(&self.focus_handle)
            .relative()
            .size_full()
            .when_some(own_background, |terminal, color| terminal.bg(color))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::scroll_page_up))
            .on_action(cx.listener(Self::scroll_page_down))
            .on_action(cx.listener(Self::increase_font_size))
            .on_action(cx.listener(Self::decrease_font_size))
            .on_action(cx.listener(Self::reset_font_size))
            .on_action(cx.listener(Self::clear_scrollback))
            .on_action(cx.listener(Self::reset_terminal))
            .on_action(cx.listener(Self::toggle_long_lines))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_right_mouse_down))
            .on_scroll(cx.listener(Self::on_scroll))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::on_middle_mouse_down))
            .drag_over::<ExternalPaths>(|style, _, _, _| style.opacity(0.7))
            .on_drop(cx.listener(Self::on_files_dropped))
            .child(
                canvas(
                    // Layout is done: we now know the pane's size in pixels.
                    // Resize the terminal to fit before painting.
                    move |bounds, window, cx| {
                        let metrics = CellMetrics::measure(&font, window);
                        let mut size = metrics.grid_size(bounds.size);
                        if long_lines {
                            size.columns = size.columns.max(LONG_LINE_COLUMNS);
                        }
                        line_bar.set_track(bounds.origin.y, bounds.size.height);
                        // The sideways scroll is worked out before this.
                        if area_width.replace(f32::from(bounds.size.width)) != f32::from(bounds.size.width) {
                            window.refresh();
                        }
                        // While an edge is dragged the program keeps its
                        // size, and gets the final one at the end: agents
                        // redraw their whole screen for every new size.
                        // (Letting go draws the window again.)
                        if !cx.has_active_drag() && terminal.resize(size) {
                            // The snapshot we're about to paint has the old
                            // size; ask for another frame with the new one.
                            window.refresh();
                        }
                        (font, metrics)
                    },
                    // Draw the screen, remembering where we drew it for
                    // mouse handling.
                    move |bounds, (font, metrics), window, cx| {
                        let origin = point(bounds.origin.x - shift, bounds.origin.y);
                        grid_origin.set(origin);
                        window.with_content_mask(Some(ContentMask { bounds }), |window| {
                            terminal_paint::paint(&snapshot, origin, &font, metrics, is_focused, window, cx);
                        });
                    },
                )
                // The bars' room is always kept, so that one showing up
                // neither covers text nor resizes the running program.
                .absolute()
                .top(PADDING_TOP)
                .left(PADDING)
                .right(px(scrollbar::WIDTH))
                .bottom(bottom + PADDING_BOTTOM),
            )
            .children(vertical_bar)
            .children(horizontal_bar)
    }
}
