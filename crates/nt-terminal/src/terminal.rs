//! A running terminal session.
//!
//! [`Terminal::spawn`] starts a program in a pseudo-terminal (PTY) and
//! returns two things:
//! - the [`Terminal`] handle, used to send input, resize, scroll and take
//!   [`Snapshot`]s of the screen;
//! - a [`TerminalEvents`] stream that tells the UI when something changed
//!   (new output to draw, a new title, a bell, the program exiting).
//!
//! ## Threads
//!
//! Alacritty's event loop runs on its own background thread. It reads the
//! program's output, parses escape sequences and updates the shared terminal
//! state (`Term`, behind a lock). It then calls our [`EventProxy`], which
//! answers questions the program asked (see below) and forwards everything
//! else to the UI through an async channel. The UI never blocks on the PTY.
//!
//! ## Questions from the program
//!
//! Programs sometimes query the terminal, e.g. "what is your background
//! colour?" or "what is your size in pixels?". The answers must be written
//! back to the program's input. [`EventProxy`] does this directly on the
//! background thread, so the UI doesn't have to be involved.

use std::borrow::Cow;
use std::fs::File;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, Once, OnceLock};

use alacritty_terminal::event::{Event as AlacrittyEvent, EventListener, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::{Config as TermConfig, Term, TermMode};
use alacritty_terminal::tty;
use alacritty_terminal::vte::ansi::Rgb as AlacrittyRgb;
use anyhow::Context as _;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};

use crate::colors::{Rgb, Theme};
use crate::input::KeyModes;
use crate::process;
use crate::snapshot::Snapshot;

/// Something that happened in a terminal that the UI may want to react to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalEvent {
    /// The screen changed; draw it again.
    Redraw,
    /// The program set the window title (`None` = reset to the default).
    TitleChanged(Option<String>),
    /// The program rang the bell (byte 7). AI agent CLIs often do this
    /// when they are waiting for input.
    Bell,
    /// The program asked to copy this text to the clipboard (OSC 52).
    CopyToClipboard(String),
    /// The program exited.
    Exited,
}

/// What a mouse selection grabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionKind {
    /// Exactly the cells dragged over (single click and drag).
    Simple,
    /// Whole words (double click).
    Word,
    /// Whole lines (triple click).
    Line,
}

/// A cell position in the visible screen, for mouse selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellPosition {
    /// Row in the visible screen (0 = top).
    pub row: usize,
    /// Column (0 = left).
    pub column: usize,
    /// True if the mouse is over the right half of the cell. Selections
    /// include a cell only once the mouse passes its middle.
    pub right_half: bool,
}

/// Stream of [`TerminalEvent`]s for one terminal. Await it from the UI.
pub type TerminalEvents = UnboundedReceiver<TerminalEvent>;

/// Size of a terminal, in character cells and in pixels per cell.
///
/// The pixel sizes are only used to answer programs that ask for them
/// (some image-capable tools do); the grid itself is measured in cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalSize {
    pub columns: u16,
    pub rows: u16,
    pub cell_width: u16,
    pub cell_height: u16,
}

impl Default for TerminalSize {
    /// The classic 80×24 terminal.
    fn default() -> Self {
        Self {
            columns: 80,
            rows: 24,
            cell_width: 8,
            cell_height: 16,
        }
    }
}

impl TerminalSize {
    /// Alacritty's PTY-level description of the same size.
    fn to_window_size(self) -> WindowSize {
        WindowSize {
            num_cols: self.columns,
            num_lines: self.rows,
            cell_width: self.cell_width,
            cell_height: self.cell_height,
        }
    }
}

/// Lets Alacritty's `Term` read our size type directly.
impl Dimensions for TerminalSize {
    fn total_lines(&self) -> usize {
        self.rows as usize
    }

    fn screen_lines(&self) -> usize {
        self.rows as usize
    }

    fn columns(&self) -> usize {
        self.columns as usize
    }
}

/// How to start a terminal session.
#[derive(Debug, Clone, Default)]
pub struct TerminalOptions {
    /// Program to run; `None` runs the user's login shell (`$SHELL`).
    pub program: Option<String>,
    /// Arguments for `program`.
    pub args: Vec<String>,
    /// Directory to start in; `None` uses the current directory.
    pub working_directory: Option<PathBuf>,
    /// Lines of scrollback history to keep.
    pub scrollback_lines: usize,
    /// Initial size. The UI resizes the terminal once it knows how much
    /// space the pane has.
    pub size: TerminalSize,
    /// Colours to draw with.
    pub theme: Theme,
}

/// A running terminal session. Dropping it stops the background thread
/// (the PTY is then closed, which ends the program).
pub struct Terminal {
    /// The terminal state, shared with the background I/O thread.
    term: Arc<FairMutex<Term<EventProxy>>>,
    /// Channel to the background thread: input bytes, resizes, shutdown.
    pty: EventLoopSender,
    /// Current size, shared with [`EventProxy`] to answer size queries.
    size: Arc<Mutex<TerminalSize>>,
    /// Colours used to resolve the screen into a [`Snapshot`]. Shared with
    /// [`EventProxy`], and replaceable at runtime ([`Self::set_theme`]).
    theme: Arc<Mutex<Theme>>,
    /// A second handle on the PTY's master side, to ask which process
    /// runs in the foreground (see [`Self::working_directory`]).
    pty_file: Option<File>,
    /// The process id of the shell (or program) we started.
    shell_pid: u32,
}

impl Terminal {
    /// Starts `options.program` (or the user's shell) in a new PTY.
    pub fn spawn(options: TerminalOptions) -> anyhow::Result<(Self, TerminalEvents)> {
        set_up_environment_once();

        let (event_tx, event_rx) = unbounded();
        let size = Arc::new(Mutex::new(options.size));
        let theme = Arc::new(Mutex::new(options.theme));

        // The proxy needs the PTY channel to answer the program's queries,
        // but that channel only exists once the event loop is created, and
        // the event loop needs the proxy. `OnceLock` breaks the cycle: we
        // create it empty and fill it in a few lines below.
        let pty_slot = Arc::new(OnceLock::new());
        let proxy = EventProxy {
            events: event_tx,
            pty: pty_slot.clone(),
            size: size.clone(),
            theme: theme.clone(),
        };

        let term_config = TermConfig {
            scrolling_history: options.scrollback_lines,
            ..TermConfig::default()
        };
        let term = Arc::new(FairMutex::new(Term::new(
            term_config,
            &options.size,
            proxy.clone(),
        )));

        let pty_options = tty::Options {
            shell: options
                .program
                .map(|program| tty::Shell::new(program, options.args)),
            working_directory: options.working_directory,
            ..tty::Options::default()
        };
        // The last argument is a window id, which Alacritty only uses to set
        // the WINDOWID environment variable for X11 programs. We have none.
        let pty = tty::new(&pty_options, options.size.to_window_size(), 0)
            .context("starting the shell in a pseudo-terminal")?;
        let shell_pid = pty.child().id();
        // Duplicating the descriptor doesn't keep the session alive: the
        // shell still ends when the I/O loop stops (it signals the shell).
        let pty_file = pty.file().try_clone().ok();

        let event_loop = EventLoop::new(term.clone(), proxy, pty, false, false)
            .context("creating the terminal I/O loop")?;
        let pty_sender = event_loop.channel();
        let _ = pty_slot.set(pty_sender.clone());
        // Runs until the program exits or we send `Msg::Shutdown`.
        event_loop.spawn();

        let terminal = Self {
            term,
            pty: pty_sender,
            size,
            theme,
            pty_file,
            shell_pid,
        };
        Ok((terminal, event_rx))
    }

    /// The folder the terminal is in: the current directory of the program
    /// in the foreground (e.g. after `cd`), or of the shell. `None` if the
    /// system won't say.
    pub fn working_directory(&self) -> Option<PathBuf> {
        match &self.pty_file {
            Some(file) => process::foreground_working_directory(file, self.shell_pid),
            None => process::working_directory_of(self.shell_pid as libc::pid_t),
        }
    }

    /// Sends bytes to the program, as if typed. Also jumps back to the
    /// bottom of the history, like every terminal does when you type.
    pub fn write(&self, bytes: impl Into<Cow<'static, [u8]>>) {
        self.term.lock().scroll_display(Scroll::Bottom);
        self.send(Msg::Input(bytes.into()));
    }

    /// Whether the program asked for pasted text to be marked as such
    /// ("bracketed paste"). Otherwise it can't tell it from typing.
    pub fn accepts_paste(&self) -> bool {
        self.term.lock().mode().contains(TermMode::BRACKETED_PASTE)
    }

    /// Pastes text. If the program asked for "bracketed paste" (most shells
    /// and editors do), the text is wrapped in markers so the program knows
    /// it was pasted and doesn't, say, run each pasted line as a command.
    pub fn paste(&self, text: &str) {
        if self.accepts_paste() {
            // Strip any end marker inside the text so it can't escape early.
            let clean = text.replace("\x1b[201~", "");
            self.write(format!("\x1b[200~{clean}\x1b[201~").into_bytes());
        } else {
            // Without bracketed paste, terminals send newlines as Enter (\r).
            self.write(text.replace("\r\n", "\r").replace('\n', "\r").into_bytes());
        }
    }

    /// Changes the terminal size. Does nothing if the size is unchanged, so
    /// it's cheap to call on every frame. Returns true if the size changed.
    pub fn resize(&self, new_size: TerminalSize) -> bool {
        // A terminal needs at least one cell to be meaningful.
        let new_size = TerminalSize {
            columns: new_size.columns.max(1),
            rows: new_size.rows.max(1),
            ..new_size
        };
        {
            let mut size = self.size.lock().unwrap();
            if *size == new_size {
                return false;
            }
            *size = new_size;
        }
        self.term.lock().resize(new_size);
        // Tells the program its new size (it receives SIGWINCH).
        self.send(Msg::Resize(new_size.to_window_size()));
        true
    }

    /// The current size.
    pub fn size(&self) -> TerminalSize {
        *self.size.lock().unwrap()
    }

    /// Scrolls the view through the history: positive `lines` scrolls up
    /// (towards older output), negative scrolls down.
    pub fn scroll(&self, lines: i32) {
        self.term.lock().scroll_display(Scroll::Delta(lines));
    }

    /// Scrolls the view to `lines` up from the newest output.
    pub fn scroll_to(&self, lines: usize) {
        let mut term = self.term.lock();
        let delta = lines.min(term.grid().history_size()) as i32 - term.grid().display_offset() as i32;
        term.scroll_display(Scroll::Delta(delta));
    }

    /// True when the program is using the "alternate screen" (full-screen
    /// programs such as vim, less or htop). The UI uses this to send mouse
    /// wheel events as arrow keys instead of scrolling the history.
    pub fn is_alternate_screen(&self) -> bool {
        self.term.lock().mode().contains(TermMode::ALT_SCREEN)
    }

    /// Settings that affect how keys are encoded for this program.
    /// `alt_is_meta` comes from user settings, the rest from the program.
    pub fn key_modes(&self, alt_is_meta: bool) -> KeyModes {
        KeyModes {
            app_cursor: self.term.lock().mode().contains(TermMode::APP_CURSOR),
            alt_is_meta,
        }
    }

    /// Starts a mouse selection at `position`, replacing any previous one.
    pub fn start_selection(&self, position: CellPosition, kind: SelectionKind) {
        let mut term = self.term.lock();
        let (point, side) = grid_point(&term, position);
        let selection_type = match kind {
            SelectionKind::Simple => SelectionType::Simple,
            SelectionKind::Word => SelectionType::Semantic,
            SelectionKind::Line => SelectionType::Lines,
        };
        term.selection = Some(Selection::new(selection_type, point, side));
    }

    /// Extends the current selection to `position` (while dragging).
    pub fn update_selection(&self, position: CellPosition) {
        let mut term = self.term.lock();
        let (point, side) = grid_point(&term, position);
        if let Some(selection) = term.selection.as_mut() {
            selection.update(point, side);
        }
    }

    /// The link at `position`: one the program attached to the text (an
    /// OSC 8 hyperlink, whatever the text says), else the address written
    /// there (see [`Self::line_at`]); `find` finds it in the line.
    pub fn link_at(&self, position: CellPosition, find: impl Fn(&str, usize) -> Option<String>) -> Option<String> {
        let term = self.term.lock();
        let (point, _) = grid_point(&term, position);
        if let Some(link) = term.grid()[point].hyperlink() {
            return Some(link.uri().to_string());
        }
        let (line, index) = logical_line(&term, point)?;
        find(&line, index)
    }

    /// The text line at `position` (with the rows it wraps onto), and the
    /// byte of it that's there.
    pub fn line_at(&self, position: CellPosition) -> Option<(String, usize)> {
        let term = self.term.lock();
        let (point, _) = grid_point(&term, position);
        logical_line(&term, point)
    }

    /// Removes the selection.
    pub fn clear_selection(&self) {
        self.term.lock().selection = None;
    }

    /// The selected text, if anything is selected.
    pub fn selection_text(&self) -> Option<String> {
        self.term
            .lock()
            .selection_to_string()
            .filter(|text| !text.is_empty())
    }

    /// Copies the visible screen, for drawing. See [`Snapshot`].
    pub fn snapshot(&self) -> Snapshot {
        let theme = self
            .theme
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        Snapshot::capture(&self.term.lock(), &theme)
    }

    /// The command line of the program running in the foreground, if it
    /// isn't the shell itself (e.g. `["claude"]` while Claude Code runs).
    pub fn foreground_command(&self) -> Option<Vec<String>> {
        process::foreground_command(self.pty_file.as_ref()?, self.shell_pid)
    }

    /// Switches to other colours (the next snapshot uses them).
    pub fn set_theme(&self, theme: Theme) {
        *self
            .theme
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = theme;
    }

    /// Forgets the scrollback history and asks the shell to redraw its
    /// prompt at the top (Ctrl+L), like `clear`.
    pub fn clear_history(&self) {
        self.term.lock().grid_mut().clear_history();
        self.write(b"\x0c".as_slice());
    }

    /// Resets the terminal state (modes, colours, charset), like `reset`.
    /// Useful when a program left the terminal in a garbled state.
    pub fn reset(&self) {
        use alacritty_terminal::vte::ansi::Handler as _;
        self.term.lock().reset_state();
        self.write(b"\x0c".as_slice());
    }

    /// Sends a message to the background thread. Failing means the thread
    /// has already stopped (the program exited), so there's nothing to do.
    fn send(&self, message: Msg) {
        if let Err(error) = self.pty.send(message) {
            log::debug!("terminal already closed: {error:?}");
        }
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        self.send(Msg::Shutdown);
    }
}

/// Receives events from Alacritty's background thread.
///
/// It answers the program's queries on the spot and forwards everything the
/// UI cares about as [`TerminalEvent`]s.
#[derive(Clone)]
struct EventProxy {
    /// Where UI events go.
    events: UnboundedSender<TerminalEvent>,
    /// Channel for writing answers back to the program; filled in right
    /// after the event loop is created (see [`Terminal::spawn`]).
    pty: Arc<OnceLock<EventLoopSender>>,
    /// Current terminal size, to answer size queries.
    size: Arc<Mutex<TerminalSize>>,
    /// Theme, to answer colour queries.
    theme: Arc<Mutex<Theme>>,
}

impl EventProxy {
    /// Writes an answer back to the program's input.
    fn reply(&self, text: String) {
        if let Some(pty) = self.pty.get() {
            let _ = pty.send(Msg::Input(Cow::Owned(text.into_bytes())));
        }
    }

    /// Forwards an event to the UI. Fails only if the UI dropped the
    /// receiver, in which case nobody is listening and that's fine.
    fn forward(&self, event: TerminalEvent) {
        let _ = self.events.unbounded_send(event);
    }

    /// The theme colour for a palette index, for answering colour queries
    /// (indices 0–255 plus the special foreground/background/cursor ones).
    fn color_for_query(&self, index: usize) -> Rgb {
        use alacritty_terminal::term::color::Colors;
        use alacritty_terminal::vte::ansi::{Color, NamedColor};

        // We don't take the terminal lock here: this runs while Alacritty
        // already holds it. Answering with theme colours is good enough.
        let no_overrides = Colors::default();
        let color = match index {
            0..=255 => Color::Indexed(index as u8),
            i if i == NamedColor::Foreground as usize => Color::Named(NamedColor::Foreground),
            i if i == NamedColor::Background as usize => Color::Named(NamedColor::Background),
            _ => Color::Named(NamedColor::Cursor),
        };
        let theme = self
            .theme
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        theme.resolve(color, &no_overrides)
    }
}

impl EventListener for EventProxy {
    fn send_event(&self, event: AlacrittyEvent) {
        match event {
            // New output was parsed: the UI should redraw.
            AlacrittyEvent::Wakeup => self.forward(TerminalEvent::Redraw),

            AlacrittyEvent::Title(title) => self.forward(TerminalEvent::TitleChanged(Some(title))),
            AlacrittyEvent::ResetTitle => self.forward(TerminalEvent::TitleChanged(None)),
            AlacrittyEvent::Bell => self.forward(TerminalEvent::Bell),
            AlacrittyEvent::ClipboardStore(_, text) => {
                self.forward(TerminalEvent::CopyToClipboard(text))
            }
            AlacrittyEvent::Exit | AlacrittyEvent::ChildExit(_) => {
                self.forward(TerminalEvent::Exited)
            }

            // The terminal itself must send bytes to the program, e.g. the
            // answer to "where is the cursor?" (DSR).
            AlacrittyEvent::PtyWrite(text) => self.reply(text),

            // "What colour is palette entry N?" (OSC 4/10/11/12).
            AlacrittyEvent::ColorRequest(index, format) => {
                let rgb = self.color_for_query(index);
                self.reply(format(AlacrittyRgb {
                    r: rgb.r,
                    g: rgb.g,
                    b: rgb.b,
                }));
            }

            // "How big are you in pixels?" (CSI 14 t).
            AlacrittyEvent::TextAreaSizeRequest(format) => {
                let size = *self.size.lock().unwrap();
                self.reply(format(size.to_window_size()));
            }

            // Reading the clipboard from a program (OSC 52 query) would let
            // any program silently read what the user copied: not allowed.
            AlacrittyEvent::ClipboardLoad(..) => {}

            // Cursor blinking and mouse cursor shape aren't handled yet.
            AlacrittyEvent::CursorBlinkingChange | AlacrittyEvent::MouseCursorDirty => {}
        }
    }
}

/// Converts a position on the visible screen into Alacritty's grid
/// coordinates, which count lines from the bottom of the history: when the
/// user has scrolled back, the top visible row has a negative line number.
/// The text of the line `point` is on, with the rows it wraps onto
/// joined (a long address spans several), and the byte of it at `point`.
fn logical_line<T>(term: &Term<T>, point: Point) -> Option<(String, usize)> {
    use alacritty_terminal::term::cell::Flags;
    let grid = term.grid();
    let last_column = Column(grid.columns().saturating_sub(1));
    let wraps = |line: Line| grid[line][last_column].flags.contains(Flags::WRAPLINE);
    let mut first = point.line;
    while first > grid.topmost_line() && wraps(first - 1) {
        first -= 1;
    }
    let mut last = point.line;
    while last < grid.bottommost_line() && wraps(last) {
        last += 1;
    }
    let mut text = String::new();
    let mut index = None;
    let mut line = first;
    while line <= last {
        for column in 0..grid.columns() {
            let cell = &grid[line][Column(column)];
            if line == point.line && column == point.column.0 {
                index = Some(text.len());
            }
            if cell.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
                continue;
            }
            text.push(cell.c);
            text.extend(cell.zerowidth().into_iter().flatten());
        }
        line += 1;
    }
    Some((text, index?))
}

fn grid_point<T>(term: &Term<T>, position: CellPosition) -> (Point, Side) {
    let display_offset = term.grid().display_offset() as i32;
    let last_column = term.grid().columns().saturating_sub(1);
    let point = Point::new(
        Line(position.row as i32 - display_offset),
        Column(position.column.min(last_column)),
    );
    let side = if position.right_half {
        Side::Right
    } else {
        Side::Left
    };
    (point, side)
}

/// Sets environment variables that programs inside the terminal rely on
/// (`TERM`, `COLORTERM`), once per process.
fn set_up_environment_once() {
    static ONCE: Once = Once::new();
    ONCE.call_once(tty::setup_env);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// Starts `/bin/sh -c <script>` in a terminal of the given size.
    /// An interactive `sh`: with job control, so each command it runs
    /// gets its own foreground process group, like in a real terminal.
    fn spawn_interactive_shell() -> (Terminal, TerminalEvents) {
        Terminal::spawn(TerminalOptions {
            program: Some("/bin/sh".into()),
            args: vec!["-i".into()],
            scrollback_lines: 100,
            ..TerminalOptions::default()
        })
        .expect("spawn terminal")
    }

    fn spawn_script(script: &str) -> (Terminal, TerminalEvents) {
        Terminal::spawn(TerminalOptions {
            program: Some("/bin/sh".into()),
            args: vec!["-c".into(), script.into()],
            scrollback_lines: 100,
            size: TerminalSize {
                columns: 40,
                rows: 5,
                ..TerminalSize::default()
            },
            ..TerminalOptions::default()
        })
        .expect("spawn terminal")
    }

    /// All rows of the screen, each without trailing spaces.
    fn screen_rows(terminal: &Terminal) -> Vec<String> {
        let snapshot = terminal.snapshot();
        (0..snapshot.rows)
            .map(|row| {
                let text: String = snapshot.row(row).iter().map(|cell| cell.ch).collect();
                text.trim_end().to_string()
            })
            .collect()
    }

    /// Waits up to two seconds for `condition` to become true.
    fn wait_until(mut condition: impl FnMut() -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if condition() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }

    #[test]
    fn program_output_appears_on_screen() {
        let (terminal, _events) = spawn_script("printf hello; sleep 1");
        assert!(wait_until(|| screen_rows(&terminal)[0] == "hello"));
    }

    #[test]
    fn scrolls_to_a_place_in_the_history() {
        // 20 lines on a 5-row screen; the cursor is on an empty last row.
        let (terminal, _events) = spawn_script("seq 20; sleep 1");
        assert!(wait_until(|| screen_rows(&terminal)[3] == "20"));
        let snapshot = terminal.snapshot();
        assert_eq!((snapshot.history, snapshot.scrolled_up), (16, 0));
        terminal.scroll_to(10);
        assert_eq!(terminal.snapshot().scrolled_up, 10);
        assert_eq!(screen_rows(&terminal)[0], "7");
        // Past the oldest line: the oldest.
        terminal.scroll_to(1000);
        assert_eq!(screen_rows(&terminal)[0], "1");
        terminal.scroll_to(0);
        assert_eq!(screen_rows(&terminal)[3], "20");
    }

    #[test]
    fn a_wider_terminal_unwraps_long_lines() {
        // 60 characters on 40 columns: two rows, then one when wider.
        let (terminal, _events) = spawn_script("printf '%060d' 7; sleep 1");
        assert!(wait_until(|| screen_rows(&terminal)[1].ends_with('7')));
        assert_eq!(terminal.snapshot().used_columns(), 40);
        terminal.resize(TerminalSize { columns: 300, ..terminal.size() });
        assert_eq!(terminal.snapshot().used_columns(), 60);
        assert!(screen_rows(&terminal)[0].ends_with('7'));
        // And wrapped again: nothing is lost, though the first part moves
        // up into the history (as when any terminal gets narrower).
        terminal.resize(TerminalSize { columns: 40, ..terminal.size() });
        assert_eq!(terminal.snapshot().history, 1);
        terminal.scroll_to(1);
        assert_eq!(screen_rows(&terminal)[..2], ["0".repeat(40), format!("{}7", "0".repeat(19))]);
    }

    #[test]
    fn working_directory_follows_cd() {
        let (terminal, _events) = spawn_script("cd / && sleep 2");
        assert!(wait_until(
            || terminal.working_directory() == Some(PathBuf::from("/"))
        ));
    }

    #[test]
    fn links_are_found_across_wrapped_rows_and_osc8() {
        // 40 columns: the address wraps onto the second row. Then a link
        // the program attached to the word "docs" (OSC 8).
        let url = "https://example.org/a/very/long/path/that/wraps";
        let script = format!("printf 'x {url} y\\r\\n\\033]8;;https://docs.example.org\\033\\\\docs\\033]8;;\\033\\\\ z'; sleep 2");
        let (terminal, _events) = spawn_script(&script);
        assert!(wait_until(|| screen_rows(&terminal).get(2).is_some_and(|row| row.starts_with("docs"))));
        // What the finder gets: the joined line and the clicked byte.
        let find = |line: &str, index: usize| Some(format!("{}@{index}", line.trim_end()));
        let at = |row, column| CellPosition { row, column, right_half: false };
        let joined = format!("x {url} y");
        assert_eq!(terminal.link_at(at(1, 3), find), Some(format!("{joined}@43")));
        assert_eq!(terminal.link_at(at(0, 2), find), Some(format!("{joined}@2")));
        assert_eq!(terminal.link_at(at(2, 1), find).as_deref(), Some("https://docs.example.org"));
        assert_eq!(terminal.link_at(at(2, 6), find).as_deref(), Some("docs z@6"));
    }

    #[test]
    fn foreground_command_names_the_running_program() {
        // A shell that runs `sleep` as a job in the foreground.
        let (terminal, _events) = spawn_interactive_shell();
        terminal.write(b"sleep 3\r".as_slice());
        assert!(wait_until(|| terminal.foreground_command().is_some_and(
            |command| command
                .first()
                .is_some_and(|program| program.ends_with("sleep"))
        )));
    }

    #[test]
    fn typed_input_reaches_the_program() {
        // `read` waits for a line, then we print it back.
        let (terminal, _events) = spawn_script("read line; printf \"got:$line\"; sleep 1");
        terminal.write(b"abc\r".as_slice());
        // The terminal echoes "abc" on the first row; our reply follows it.
        assert!(wait_until(|| screen_rows(&terminal)
            .iter()
            .any(|row| row == "got:abc")));
    }

    #[test]
    fn selection_returns_the_selected_text() {
        let (terminal, _events) = spawn_script("printf 'hello world'; sleep 1");
        assert!(wait_until(|| screen_rows(&terminal)[0] == "hello world"));

        // Drag from the left half of column 0 to the right half of column 4.
        let at = |column, right_half| CellPosition {
            row: 0,
            column,
            right_half,
        };
        terminal.start_selection(at(0, false), SelectionKind::Simple);
        terminal.update_selection(at(4, true));
        assert_eq!(terminal.selection_text().as_deref(), Some("hello"));

        terminal.clear_selection();
        assert_eq!(terminal.selection_text(), None);
    }

    #[test]
    fn resize_changes_the_grid() {
        let (terminal, _events) = spawn_script("sleep 1");
        terminal.resize(TerminalSize {
            columns: 20,
            rows: 3,
            ..TerminalSize::default()
        });
        let snapshot = terminal.snapshot();
        assert_eq!((snapshot.columns, snapshot.rows), (20, 3));
    }
}
