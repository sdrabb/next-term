//! A small multi-line text box (for commit messages, and questions to AI
//! agents: there Enter submits, and Shift+Enter starts a new line).
//!
//! Plain text with one cursor: typing, Enter for a new line, Backspace /
//! Delete, arrows, Home / End, and paste. Ctrl+Enter (Cmd+Enter on macOS)
//! submits; Escape gives the focus back. The owner reads and sets the text
//! and listens to [`TextAreaEvent`]s.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, ClipboardItem, Context, EventEmitter, FocusHandle, Focusable, InteractiveElement as _,
    IntoElement, KeyDownEvent, MouseButton, ParentElement as _, Render, SharedString, Styled as _,
    Window, div, px,
};

use crate::actions::{Copy, Paste};
use crate::chrome;

/// What the text box tells its owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextAreaEvent {
    /// Ctrl+Enter (Cmd+Enter): e.g. commit.
    Submit,
    /// Escape: the user is done typing.
    Cancel,
}

/// The text and cursor, and the editing rules (no UI, so it's testable).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Content {
    text: String,
    /// The cursor, as a char index into `text`.
    cursor: usize,
}

impl Content {
    /// The byte offset of char index `index`.
    fn byte_at(&self, index: usize) -> usize {
        self.text
            .char_indices()
            .nth(index)
            .map_or(self.text.len(), |(byte, _)| byte)
    }

    fn len(&self) -> usize {
        self.text.chars().count()
    }

    fn insert(&mut self, text: &str) {
        let byte = self.byte_at(self.cursor);
        self.text.insert_str(byte, text);
        self.cursor += text.chars().count();
    }

    /// Removes the chars `start..end` (char indices).
    fn remove(&mut self, start: usize, end: usize) {
        let (from, to) = (self.byte_at(start), self.byte_at(end));
        self.text.replace_range(from..to, "");
        self.cursor = start;
    }

    /// The (line, column) of the cursor.
    fn cursor_line_column(&self) -> (usize, usize) {
        let before: String = self.text.chars().take(self.cursor).collect();
        let line = before.matches('\n').count();
        let column = before
            .rsplit('\n')
            .next()
            .map_or(0, |last| last.chars().count());
        (line, column)
    }

    /// The char index of (line, column), clamped to the text.
    fn index_of(&self, line: usize, column: usize) -> usize {
        let mut index = 0;
        for (number, text) in self.text.split('\n').enumerate() {
            let length = text.chars().count();
            if number == line {
                return index + column.min(length);
            }
            index += length + 1;
        }
        self.len()
    }
}

/// The text box.
pub struct TextArea {
    content: Content,
    /// Shown faintly while the text is empty.
    placeholder: SharedString,
    /// Enter alone submits.
    enter_submits: bool,
    focus_handle: FocusHandle,
}

impl EventEmitter<TextAreaEvent> for TextArea {}

impl Focusable for TextArea {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl TextArea {
    pub fn new(placeholder: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        Self {
            content: Content::default(),
            placeholder: placeholder.into(),
            enter_submits: false,
            focus_handle: cx.focus_handle(),
        }
    }

    /// A box where Enter submits, as in a chat.
    pub fn for_question(placeholder: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        Self { enter_submits: true, ..Self::new(placeholder, cx) }
    }

    pub fn text(&self) -> &str {
        &self.content.text
    }

    /// Replaces the text; the cursor goes to its end.
    pub fn set_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.content.text = text.into();
        self.content.cursor = self.content.len();
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        let content = &mut self.content;
        let length = content.len();
        let cursor = content.cursor;
        let (line, column) = content.cursor_line_column();
        match keystroke.key.as_str() {
            "enter" if modifiers.control || modifiers.platform => {
                cx.emit(TextAreaEvent::Submit);
            }
            "enter" if self.enter_submits && !modifiers.shift => cx.emit(TextAreaEvent::Submit),
            "enter" => content.insert("\n"),
            "escape" => cx.emit(TextAreaEvent::Cancel),
            "backspace" if cursor > 0 => content.remove(cursor - 1, cursor),
            "delete" if cursor < length => content.remove(cursor, cursor + 1),
            "left" => content.cursor = cursor.saturating_sub(1),
            "right" => content.cursor = (cursor + 1).min(length),
            "up" if line > 0 => content.cursor = content.index_of(line - 1, column),
            "down" => content.cursor = content.index_of(line + 1, column),
            "home" => content.cursor = content.index_of(line, 0),
            "end" => content.cursor = content.index_of(line, usize::MAX),
            // Typed text (letters, digits, accents, space...), but not
            // shortcuts with Ctrl / Cmd.
            _ if !modifiers.control && !modifiers.platform => {
                let Some(typed) = keystroke.key_char.as_deref() else {
                    return;
                };
                content.insert(typed);
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.content.insert(&text.replace("\r\n", "\n"));
            cx.notify();
        }
    }

    /// Copies the whole text (there's no selection).
    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(self.content.text.clone()));
    }
}

impl Render for TextArea {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus_handle.is_focused(window);
        let (cursor_line, cursor_column) = self.content.cursor_line_column();

        let mut lines = div().flex().flex_col();
        if self.content.text.is_empty() {
            let cursor = focused.then(|| div().w(px(2.0)).h(px(16.0)).bg(chrome::accent()));
            let placeholder = div().text_color(chrome::hint_text()).child(self.placeholder.clone());
            lines = lines.child(div().flex().min_h(px(18.0)).children(cursor).child(placeholder));
        } else {
            for (number, text) in self.content.text.split('\n').enumerate() {
                // One piece per word, so that long lines go on below.
                let mut row = div().flex().flex_row().flex_wrap().min_h(px(18.0)).whitespace_nowrap();
                if focused && number == cursor_line {
                    // The line split at the cursor, with a thin bar between.
                    let split = text
                        .char_indices()
                        .nth(cursor_column)
                        .map_or(text.len(), |(byte, _)| byte);
                    let cursor = || div().w(px(2.0)).h(px(16.0)).bg(chrome::accent());
                    let mut start = 0;
                    let mut drawn = false;
                    for word in text.split_inclusive(' ') {
                        let end = start + word.len();
                        if !drawn && split < end {
                            // The cursor's word stays in one piece.
                            let (before, after) = word.split_at(split - start);
                            row = row.child(
                                div().flex().child(before.to_string()).child(cursor()).child(after.to_string()),
                            );
                            drawn = true;
                        } else {
                            row = row.child(word.to_string());
                        }
                        start = end;
                    }
                    if !drawn {
                        row = row.child(cursor());
                    }
                } else {
                    row = row.children(text.split_inclusive(' ').map(str::to_string));
                }
                lines = lines.child(row);
            }
        }

        div()
            .key_context("TextArea")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::copy))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                }),
            )
            // Middle click: pastes the text selected last, at the cursor.
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|this, _, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    if let Some(text) = crate::primary::get(cx) {
                        this.content.insert(&text.replace("\r\n", "\n"));
                    }
                    cx.notify();
                }),
            )
            // A question's box grows with it.
            .map(|area| if self.enter_submits { area.w_full().min_h(px(58.0)) } else { area.size_full() })
            .p_2()
            .border_1()
            .border_color(if focused {
                chrome::accent()
            } else {
                chrome::divider()
            })
            .bg(chrome::window_background())
            .text_color(chrome::bar_text())
            .child(lines)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_deleting_and_moving_between_lines() {
        let mut content = Content::default();
        content.insert("Fix bug");
        content.insert("\n\nDetails è");
        assert_eq!(content.text, "Fix bug\n\nDetails è");
        assert_eq!(content.cursor_line_column(), (2, 9));

        // Up twice: to the first line, same column (clamped to its end).
        content.cursor = content.index_of(1, 9);
        content.cursor = content.index_of(0, 9);
        assert_eq!(content.cursor_line_column(), (0, 7));

        // Backspace on a multi-byte char.
        content.cursor = content.len();
        content.remove(content.cursor - 1, content.cursor);
        assert_eq!(content.text, "Fix bug\n\nDetails ");
    }
}
