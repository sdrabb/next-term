//! Naming terminals: a double-click on a terminal's title bar or tab turns
//! the title into a text box.
//!
//! Enter (or clicking elsewhere) keeps the name, Escape doesn't. The name
//! then stays whatever the program calls itself; an empty one goes back to
//! the program's title. Names are saved with the session.

use gpui::{
    AnyElement, Context, FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton,
    ParentElement as _, Styled as _, Subscription, Window, div,
};
use nt_workspace::PaneId;

use super::{PaneView, Workspace};
use crate::actions::{Copy, Paste};
use crate::line_input::{LineInput, LineKey, key_context};
use crate::{chrome, syntax_theme};

/// Where the text box is: where the double-click was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RenamePlace {
    TitleBar,
    Tab,
}

/// A terminal being named.
pub(super) struct Rename {
    pane: PaneId,
    place: RenamePlace,
    /// The title when the box opened: left as it is, nothing is named.
    original: String,
    input: LineInput,
    focus_handle: FocusHandle,
    _blur: Subscription,
}

impl Workspace {
    /// Opens the text box for terminal `pane` (editors are named after
    /// their file, so nothing happens for those).
    pub(super) fn start_rename(
        &mut self,
        pane: PaneId,
        place: RenamePlace,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(PaneView::Terminal(_)) = self.panes.get(&pane).map(|pane| &pane.view) else {
            return;
        };
        // The pane gets the focus back when the box closes.
        self.on_pane_clicked(pane, cx);
        let original = self.pane_title(pane, cx);
        let focus_handle = cx.focus_handle();
        let handle = focus_handle.clone();
        let blur = cx.on_blur(&focus_handle, window, move |this, window, cx| {
            // Not when only the window lost the focus (the box still has it
            // when the window comes back), nor for a box closed since.
            let is_open = this.rename.as_ref().is_some_and(|rename| rename.focus_handle == handle);
            if is_open && !handle.is_focused(window) {
                this.keep_name(cx);
            }
        });
        window.focus(&focus_handle, cx);
        self.rename = Some(Rename {
            pane,
            place,
            input: LineInput::new(original.clone()),
            original,
            focus_handle,
            _blur: blur,
        });
        cx.notify();
    }

    /// Closes the text box and names the terminal.
    fn keep_name(&mut self, cx: &mut Context<Self>) {
        let Some(rename) = self.rename.take() else { return };
        cx.notify();
        if rename.input.text() == rename.original {
            return;
        }
        if let Some(PaneView::Terminal(view)) = self.panes.get(&rename.pane).map(|pane| &pane.view) {
            view.update(cx, |view, cx| view.set_custom_title(Some(rename.input.text()), cx));
        }
    }

    fn on_rename_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rename) = &mut self.rename else { return };
        match rename.input.key(&event.keystroke) {
            LineKey::Submit => {
                self.keep_name(cx);
                self.focus_active_pane(window, cx);
            }
            LineKey::Cancel => {
                self.rename = None;
                self.focus_active_pane(window, cx);
            }
            LineKey::Changed => cx.notify(),
            LineKey::Ignored => return,
        }
        cx.stop_propagation();
    }

    /// The text box, if `pane` is being named at `place`.
    pub(super) fn render_rename(
        &self,
        pane: PaneId,
        place: RenamePlace,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let rename = self.rename.as_ref().filter(|rename| rename.pane == pane && rename.place == place)?;
        Some(
            div()
                .key_context(key_context(Some("RenameInput"), ""))
                .track_focus(&rename.focus_handle)
                .on_key_down(cx.listener(Self::on_rename_key))
                .on_action(cx.listener(|this, _: &Paste, _, cx| {
                    if let Some(rename) = &mut this.rename
                        && rename.input.paste(cx)
                    {
                        cx.notify();
                    }
                }))
                .on_action(cx.listener(|this, _: &Copy, _, cx| {
                    if let Some(rename) = &this.rename {
                        rename.input.copy(cx);
                    }
                }))
                // Clicks in the box aren't clicks on the tab under it.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .cursor_text()
                .px_1()
                .rounded_sm()
                .overflow_hidden()
                .bg(chrome::window_background())
                .child(rename.input.render(syntax_theme::text()))
                .into_any_element(),
        )
    }
}
