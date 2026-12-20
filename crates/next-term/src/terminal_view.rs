//! A pane that shows one terminal session.
//!
//! `TerminalView` connects a [`Terminal`] (from the `nt-terminal` crate) to
//! the UI:
//! - **Output:** a background task waits for [`TerminalEvent`]s and asks GPUI
//!   to redraw; each frame takes a [`Snapshot`](nt_terminal::Snapshot) of the
//!   screen and hands it to [`terminal_paint`](crate::terminal_paint).
//! - **Input:** key presses are translated into a framework-neutral
//!   [`KeyInput`] and encoded into bytes for the program.
//! - **Size:** while painting we know how many pixels the pane has, so we
//!   work out how many rows and columns fit and resize the terminal.
//!
//! The view tells its parent about title changes and the program exiting by
//! emitting [`TerminalViewEvent`]s.

use std::sync::Arc;

use futures::StreamExt as _;
use gpui::{
    App, AppContext as _, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    ParentElement as _, Render, ScrollEvent, Styled as _, Task, Window, canvas, div, px,
};
use nt_config::Config;
use nt_terminal::{KeyInput, Terminal, TerminalEvent, TerminalEvents, TerminalOptions, Theme};

use crate::actions::{Paste, ScrollPageDown, ScrollPageUp};
use crate::terminal_paint::{self, CellMetrics, FontSettings};

/// Events a terminal pane reports to whoever owns it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalViewEvent {
    /// The program changed the title; read it with [`TerminalView::title`].
    TitleChanged,
    /// The program exited; the pane has nothing more to show.
    Exited,
}

/// A pane showing one terminal session.
pub struct TerminalView {
    /// The session. Shared (`Arc`) because the paint code, which runs
    /// outside of this view, needs it to resize the terminal.
    terminal: Arc<Terminal>,
    /// Lets GPUI know whether this pane has keyboard focus.
    focus_handle: FocusHandle,
    /// Font used to draw the grid.
    font: FontSettings,
    /// Title set by the program, if any.
    title: Option<String>,
    /// Whether Option/Alt acts as Meta (see `nt_config::TerminalConfig`).
    option_as_meta: bool,
    /// Trackpads scroll by fractions of a line; we keep the remainder so
    /// slow scrolling still moves eventually.
    pending_scroll_lines: f32,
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
    /// Starts the user's shell (or the configured program) and returns a
    /// view showing it.
    pub fn spawn(config: &Config, cx: &mut App) -> anyhow::Result<Entity<Self>> {
        let options = TerminalOptions {
            program: config.terminal.shell.clone(),
            args: config.terminal.shell_args.clone(),
            // Start where next-term was launched from, like other terminals.
            working_directory: std::env::current_dir().ok(),
            scrollback_lines: config.terminal.scrollback_lines,
            theme: Theme::default(),
            // The real size is set on the first frame, once the pane is laid out.
            size: Default::default(),
        };
        let (terminal, events) = Terminal::spawn(options)?;

        let font = FontSettings {
            family: config.font.family.clone().into(),
            size: px(config.font.size),
            line_height: config.font.line_height,
        };
        let option_as_meta = config.terminal.option_as_meta;

        Ok(cx.new(|cx| Self {
            terminal: Arc::new(terminal),
            focus_handle: cx.focus_handle(),
            font,
            title: None,
            option_as_meta,
            pending_scroll_lines: 0.0,
            _event_task: Self::forward_events(events, cx),
        }))
    }

    /// The title the program set, if any.
    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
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
                // M2 turns this into a "waiting for input" notification for
                // AI agent panes. For now just note it.
                TerminalEvent::Bell => log::debug!("bell"),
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
        if let Some(bytes) = nt_terminal::encode_key(&input, modes) {
            self.terminal.write(bytes);
            // We handled the key: don't let anything else act on it.
            cx.stop_propagation();
        }
    }

    /// Pastes the clipboard's text into the terminal.
    fn paste(&mut self, _: &Paste, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.terminal.paste(&text);
        }
    }

    /// Scrolls the history up by one screen.
    fn scroll_page_up(&mut self, _: &ScrollPageUp, _window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.terminal.size().rows as i32;
        self.terminal.scroll(rows);
        cx.notify();
    }

    /// Scrolls the history down by one screen.
    fn scroll_page_down(
        &mut self,
        _: &ScrollPageDown,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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

    /// Clicking the pane gives it keyboard focus.
    fn on_mouse_down(&mut self, _: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
    }
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let snapshot = self.terminal.snapshot();
        let is_focused = self.focus_handle.is_focused(window);
        let background = terminal_paint::to_hsla(snapshot.background);

        // Values moved into the paint closures below.
        let terminal = self.terminal.clone();
        let font = self.font.clone();

        div()
            .key_context("Terminal")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(background)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::scroll_page_up))
            .on_action(cx.listener(Self::scroll_page_down))
            .on_scroll(cx.listener(Self::on_scroll))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .child(
                canvas(
                    // Layout is done: we now know the pane's size in pixels.
                    // Resize the terminal to fit before painting.
                    move |bounds, window, _cx| {
                        let metrics = CellMetrics::measure(&font, window);
                        let size = metrics.grid_size(bounds.size);
                        if terminal.resize(size) {
                            // The snapshot we're about to paint has the old
                            // size; ask for another frame with the new one.
                            window.refresh();
                        }
                        (font, metrics)
                    },
                    // Draw the screen.
                    move |bounds, (font, metrics), window, cx| {
                        terminal_paint::paint(
                            &snapshot,
                            bounds.origin,
                            &font,
                            metrics,
                            is_focused,
                            window,
                            cx,
                        );
                    },
                )
                .size_full(),
            )
    }
}
