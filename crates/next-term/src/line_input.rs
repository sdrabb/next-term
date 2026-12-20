//! A one-line text input drawn inside a view (adding a task in TODO, a
//! buy in Investments, ...): typing, a cursor (← → Home End, Ctrl+← →
//! by word, a click), Backspace / Delete (Ctrl: a word), paste and copy.
//!
//! The owning view keeps a [`LineInput`], passes it its key presses
//! ([`LineInput::key`]) and draws it ([`LineInput::render`]). For paste and
//! copy, the view puts "TextArea" in its key context while the input is
//! open (so Ctrl+V / Ctrl+C, Cmd on macOS, become `Paste` / `Copy`), and
//! calls [`LineInput::paste`] / [`LineInput::copy`] from its handlers.

use gpui::{App, ClipboardItem, IntoElement, Keystroke, ParentElement as _, Rgba, Styled as _, div, px};
use nt_editor::LineEdit;

use crate::chrome;

/// What a key did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKey {
    /// Enter.
    Submit,
    /// Escape.
    Cancel,
    /// The text or the cursor changed.
    Changed,
    /// Not for the input (e.g. a shortcut).
    Ignored,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LineInput(LineEdit);

impl LineInput {
    /// With `text`, the cursor at its end.
    pub fn new(text: impl Into<String>) -> Self {
        Self(LineEdit::new(text))
    }

    pub fn text(&self) -> &str {
        self.0.text()
    }

    /// Types `text` (one line) at the cursor.
    pub fn insert(&mut self, text: &str) {
        self.0.insert(text);
    }

    /// Handles a key press.
    pub fn key(&mut self, keystroke: &Keystroke) -> LineKey {
        let modifiers = keystroke.modifiers;
        // Ctrl on Linux, Alt (Option) on macOS: by word.
        let by_word = modifiers.control || modifiers.alt;
        let line = &mut self.0;
        match keystroke.key.as_str() {
            "enter" => return LineKey::Submit,
            "escape" => return LineKey::Cancel,
            "backspace" if modifiers.platform => line.delete_to_start(),
            "backspace" => line.backspace(by_word),
            "delete" => line.delete(by_word),
            "left" if modifiers.platform => line.move_to_start(),
            "right" if modifiers.platform => line.move_to_end(),
            "left" => line.move_left(by_word),
            "right" => line.move_right(by_word),
            "home" => line.move_to_start(),
            "end" => line.move_to_end(),
            // Readline's: Ctrl+A / Ctrl+E start / end, Ctrl+U clears
            // before the cursor, Ctrl+W deletes a word.
            "a" if modifiers.control => line.move_to_start(),
            "e" if modifiers.control => line.move_to_end(),
            "u" if modifiers.control => line.delete_to_start(),
            "w" if modifiers.control => line.backspace(true),
            "up" | "down" | "tab" => {}
            _ if modifiers.control || modifiers.platform => return LineKey::Ignored,
            _ => match keystroke.key_char.as_deref() {
                Some(typed) if !typed.chars().any(char::is_control) => line.insert(typed),
                _ if keystroke.key == "space" => line.insert(" "),
                _ => return LineKey::Ignored,
            },
        }
        LineKey::Changed
    }

    /// Inserts the clipboard's text (one line: line breaks become spaces).
    pub fn paste(&mut self, cx: &mut App) -> bool {
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else { return false };
        let line = text.trim_end_matches(['\n', '\r']).replace("\r\n", " ").replace(['\n', '\r', '\t'], " ");
        self.insert(&line);
        true
    }

    /// Copies the whole text.
    pub fn copy(&self, cx: &mut App) {
        cx.write_to_clipboard(ClipboardItem::new_string(self.text().to_string()));
    }

    /// The text with a cursor bar character in it, for where a long line
    /// must wrap (the narrow file tree).
    pub fn text_with_bar(&self) -> String {
        let (before, after) = self.0.split();
        format!("{before}▏{after}")
    }

    /// The text with a cursor bar, in `color`.
    pub fn render(&self, color: Rgba) -> impl IntoElement + use<> {
        render_line(&self.0, color)
    }
}

/// `line` with a cursor bar, in `color`.
pub fn render_line(line: &LineEdit, color: Rgba) -> impl IntoElement + use<> {
    let (before, after) = line.split();
    div()
        .flex()
        .flex_row()
        .flex_shrink_0()
        .items_center()
        .whitespace_nowrap()
        .text_color(color)
        .child(before.to_string())
        .child(div().w(px(2.0)).h(px(15.0)).bg(chrome::accent()))
        .child(after.to_string())
}

/// The key context of a view with an input: `typing` (plus "TextArea",
/// for Ctrl+V / Ctrl+C) while the input is open, else `list`.
/// The clipboard's text as one line, for a search or name box: its first
/// non-empty line, tabs as spaces, other control characters dropped.
pub fn clipboard_line(cx: &gpui::App) -> Option<String> {
    one_line(&cx.read_from_clipboard()?.text()?)
}

/// `text` as one line, the same way.
pub fn one_line(text: &str) -> Option<String> {
    let line = text.lines().find(|line| !line.trim().is_empty())?;
    let line: String = line.replace('\t', " ").chars().filter(|ch| !ch.is_control()).collect();
    (!line.is_empty()).then_some(line)
}

pub fn key_context(typing: Option<&str>, list: &str) -> gpui::KeyContext {
    let mut context = gpui::KeyContext::default();
    match typing {
        Some(name) => {
            context.add(name.to_string());
            context.add("TextArea");
        }
        None => context.add(list.to_string()),
    }
    context
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(input: &mut LineInput, keys: &'static str) -> LineKey {
        let mut result = LineKey::Ignored;
        for key in keys.split(' ') {
            let mut keystroke = Keystroke::parse(key).unwrap();
            if keystroke.key.chars().count() == 1 && !keystroke.modifiers.control {
                let typed = if keystroke.modifiers.shift { keystroke.key.to_uppercase() } else { keystroke.key.clone() };
                keystroke.key_char = Some(typed);
            }
            result = input.key(&keystroke);
        }
        result
    }

    #[test]
    fn editing_in_the_middle() {
        let mut input = LineInput::new("flash board");
        press(&mut input, "left left left left left space");
        assert_eq!(input.text(), "flash  board");
        press(&mut input, "backspace t h e space");
        assert_eq!(input.text(), "flash the board");
        press(&mut input, "home delete shift-f end");
        assert_eq!(input.text(), "Flash the board");
        press(&mut input, "ctrl-left ctrl-backspace");
        assert_eq!(input.text(), "Flash board");
        press(&mut input, "ctrl-a ctrl-right ctrl-delete");
        assert_eq!(input.text(), "Flash");
        assert_eq!(press(&mut input, "ctrl-v"), LineKey::Ignored, "left to the Paste action");
        assert_eq!(press(&mut input, "enter"), LineKey::Submit);
        assert_eq!(press(&mut input, "escape"), LineKey::Cancel);
        press(&mut input, "ctrl-u");
        assert_eq!(input.text(), "");
    }

    #[test]
    fn multibyte_text() {
        let mut input = LineInput::new("perché");
        press(&mut input, "backspace è");
        assert_eq!(input.text(), "perchè");
        press(&mut input, "left x");
        assert_eq!(input.text(), "perchxè");
        assert_eq!(input.text_with_bar(), "perchx▏è");
    }
}
