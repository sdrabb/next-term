//! The workspace: the root view of a window.
//!
//! It owns the panes shown in the window and decides how they are laid out.
//! In M0 there is exactly one pane, a terminal. M1 replaces it with a tree of
//! splits and tabs (see docs/DESIGN.md), which will live in its own crate
//! (`nt-workspace`); this view will then just render that tree.

use gpui::{
    Context, Entity, Focusable as _, IntoElement, ParentElement as _, Render, Styled as _,
    Subscription, Window, div, rgb,
};
use nt_config::Config;

use crate::terminal_view::{TerminalView, TerminalViewEvent};

/// Title shown when the program in the terminal hasn't set one.
const DEFAULT_TITLE: &str = "next-term";

/// The root view of a window.
pub struct Workspace {
    /// The single terminal pane, or `None` if it failed to start (we then
    /// show the error instead of crashing).
    terminal: Option<Entity<TerminalView>>,
    /// Why the terminal failed to start, shown to the user.
    error: Option<String>,
    /// Keeps our subscription to the terminal's events alive. GPUI cancels
    /// a subscription when its handle is dropped.
    _terminal_subscription: Option<Subscription>,
}

impl Workspace {
    /// Builds the workspace and starts its first terminal.
    pub fn new(config: &Config, window: &mut Window, cx: &mut Context<Self>) -> Self {
        window.set_window_title(DEFAULT_TITLE);

        let terminal = match TerminalView::spawn(config, cx) {
            Ok(view) => view,
            Err(error) => {
                log::error!("could not start the terminal: {error:#}");
                return Self {
                    terminal: None,
                    error: Some(format!("{error:#}")),
                    _terminal_subscription: None,
                };
            }
        };

        // React to what happens in the terminal (title changes, exit).
        let subscription = cx.subscribe_in(&terminal, window, Self::on_terminal_event);

        // Focus the terminal so typing goes straight to the shell.
        window.focus(&terminal.focus_handle(cx), cx);

        Self {
            terminal: Some(terminal),
            error: None,
            _terminal_subscription: Some(subscription),
        }
    }

    /// Handles events emitted by the terminal pane.
    fn on_terminal_event(
        &mut self,
        terminal: &Entity<TerminalView>,
        event: &TerminalViewEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            TerminalViewEvent::TitleChanged => {
                let title = terminal
                    .read(cx)
                    .title()
                    .unwrap_or(DEFAULT_TITLE)
                    .to_string();
                window.set_window_title(&title);
            }
            // With a single pane, the shell exiting means we're done.
            // Once there are several panes (M1) this closes just that pane.
            TerminalViewEvent::Exited => cx.quit(),
        }
    }
}

impl Render for Workspace {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let root = div().size_full().bg(rgb(0x1e1e2e));
        match (&self.terminal, &self.error) {
            (Some(terminal), _) => root.child(terminal.clone()),
            (None, Some(error)) => root
                .p_4()
                .text_color(rgb(0xf38ba8))
                .child(format!("Could not start the terminal: {error}")),
            (None, None) => root,
        }
    }
}
