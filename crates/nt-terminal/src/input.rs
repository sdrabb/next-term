//! Keyboard input encoding.
//!
//! A terminal program doesn't receive "key events": it reads bytes. Typing
//! `a` sends the byte `a`, Enter sends `\r`, Ctrl+C sends byte 3, and the
//! arrow keys send short escape sequences such as `ESC [ A`. This module
//! turns a keystroke into those bytes.
//!
//! The UI layer converts its own key events into a [`KeyInput`] (so this
//! crate stays independent of the UI framework) and calls [`encode_key`].

/// A keystroke, described independently of any UI framework.
#[derive(Debug, Clone, Copy)]
pub struct KeyInput<'a> {
    /// The key's name: a single character such as `"a"` or `";"`, or a named
    /// key such as `"enter"`, `"up"`, `"f5"`, `"space"`.
    pub key: &'a str,
    /// The text this keystroke would type, if any, taking the keyboard
    /// layout into account (e.g. `"@"` for Option+ò on an Italian Mac).
    pub text: Option<&'a str>,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

/// Terminal and user settings that change how keys are encoded.
#[derive(Debug, Clone, Copy, Default)]
pub struct KeyModes {
    /// The program asked for "application cursor keys" (vim, less and
    /// others do). Arrow keys then send `ESC O A` instead of `ESC [ A`.
    pub app_cursor: bool,
    /// Treat Alt/Option as "Meta": send `ESC` followed by the key, as
    /// shells and Emacs expect for word movement (Alt+B, Alt+F).
    ///
    /// Off by default on macOS, where Option types characters such as `@`,
    /// `#` and `[` on many keyboard layouts.
    pub alt_is_meta: bool,
}

/// Returns the bytes to send to the terminal program for a keystroke, or
/// `None` if the keystroke produces no input (e.g. a lone Shift press).
pub fn encode_key(input: &KeyInput, modes: KeyModes) -> Option<Vec<u8>> {
    // Named keys (Enter, arrows, F-keys, ...) have fixed encodings.
    if let Some(bytes) = encode_named_key(input, modes) {
        return Some(bytes);
    }

    // Ctrl+<key> sends a control character, e.g. Ctrl+C sends byte 3.
    if input.ctrl
        && let Some(byte) = control_byte(input.key)
    {
        return Some(with_meta_prefix(vec![byte], input.alt));
    }

    // Alt as Meta: ESC followed by the plain key (shifted if Shift is held).
    if input.alt && modes.alt_is_meta && input.key.chars().count() == 1 {
        let key = if input.shift {
            input.key.to_uppercase()
        } else {
            input.key.to_string()
        };
        return Some(with_meta_prefix(key.into_bytes(), true));
    }

    // Everything else: send the text the keystroke types, if any.
    input
        .text
        .filter(|text| !text.is_empty())
        .map(|text| text.as_bytes().to_vec())
}

/// Encodes keys that have a name rather than a character.
fn encode_named_key(input: &KeyInput, modes: KeyModes) -> Option<Vec<u8>> {
    // xterm encodes modifiers on special keys as a number:
    // 1 + (Shift ? 1) + (Alt ? 2) + (Ctrl ? 4). 1 means "no modifiers".
    let modifier_code = 1 + input.shift as u8 + (input.alt as u8) * 2 + (input.ctrl as u8) * 4;
    let has_modifiers = modifier_code > 1;

    let bytes: Vec<u8> = match input.key {
        "enter" => with_meta_prefix(b"\r".to_vec(), input.alt),
        // Most programs expect DEL (127) for Backspace; Ctrl+Backspace sends
        // BS (8), which many shells treat as "delete word".
        "backspace" if input.ctrl => with_meta_prefix(vec![0x08], input.alt),
        "backspace" => with_meta_prefix(vec![0x7f], input.alt),
        "tab" if input.shift => b"\x1b[Z".to_vec(),
        "tab" => b"\t".to_vec(),
        "escape" => b"\x1b".to_vec(),
        "space" if input.ctrl => vec![0x00],
        "space" => with_meta_prefix(b" ".to_vec(), input.alt && modes.alt_is_meta),

        // Arrow keys, Home and End use a final letter.
        "up" => cursor_key(b'A', modifier_code, modes.app_cursor),
        "down" => cursor_key(b'B', modifier_code, modes.app_cursor),
        "right" => cursor_key(b'C', modifier_code, modes.app_cursor),
        "left" => cursor_key(b'D', modifier_code, modes.app_cursor),
        "home" => cursor_key(b'H', modifier_code, modes.app_cursor),
        "end" => cursor_key(b'F', modifier_code, modes.app_cursor),

        // Other editing keys use `ESC [ <number> ~`.
        "insert" => tilde_key(2, modifier_code),
        "delete" => tilde_key(3, modifier_code),
        "pageup" => tilde_key(5, modifier_code),
        "pagedown" => tilde_key(6, modifier_code),

        // F1–F4 use `ESC O P..S` (or `ESC [ 1;m P..S` with modifiers).
        "f1" | "f2" | "f3" | "f4" => {
            let letter = b"PQRS"[(input.key.as_bytes()[1] - b'1') as usize];
            if has_modifiers {
                format!("\x1b[1;{modifier_code}{}", letter as char).into_bytes()
            } else {
                vec![0x1b, b'O', letter]
            }
        }
        // F5–F12 use `ESC [ <number> ~` with irregular numbers.
        "f5" => tilde_key(15, modifier_code),
        "f6" => tilde_key(17, modifier_code),
        "f7" => tilde_key(18, modifier_code),
        "f8" => tilde_key(19, modifier_code),
        "f9" => tilde_key(20, modifier_code),
        "f10" => tilde_key(21, modifier_code),
        "f11" => tilde_key(23, modifier_code),
        "f12" => tilde_key(24, modifier_code),

        _ => return None,
    };
    Some(bytes)
}

/// Encodes an arrow, Home or End key.
///
/// Without modifiers: `ESC [ <letter>`, or `ESC O <letter>` when the program
/// asked for application cursor keys. With modifiers: `ESC [ 1 ; <m> <letter>`.
fn cursor_key(letter: u8, modifier_code: u8, app_cursor: bool) -> Vec<u8> {
    if modifier_code > 1 {
        format!("\x1b[1;{modifier_code}{}", letter as char).into_bytes()
    } else if app_cursor {
        vec![0x1b, b'O', letter]
    } else {
        vec![0x1b, b'[', letter]
    }
}

/// Encodes a key of the form `ESC [ <number> ~`, adding `;<m>` for modifiers.
fn tilde_key(number: u8, modifier_code: u8) -> Vec<u8> {
    if modifier_code > 1 {
        format!("\x1b[{number};{modifier_code}~").into_bytes()
    } else {
        format!("\x1b[{number}~").into_bytes()
    }
}

/// The control character for Ctrl+<key>, if there is one.
///
/// Letters map to 1–26 (Ctrl+A = 1, ..., Ctrl+Z = 26); a few punctuation
/// keys map to the remaining control characters, as in every terminal.
fn control_byte(key: &str) -> Option<u8> {
    let mut chars = key.chars();
    let ch = chars.next()?;
    if chars.next().is_some() {
        return None; // Not a single character.
    }
    match ch.to_ascii_lowercase() {
        c @ 'a'..='z' => Some(c as u8 - b'a' + 1),
        '@' | '2' => Some(0x00),
        '[' | '3' => Some(0x1b),
        '\\' | '4' => Some(0x1c),
        ']' | '5' => Some(0x1d),
        '^' | '6' => Some(0x1e),
        '_' | '-' | '7' => Some(0x1f),
        '?' | '8' => Some(0x7f),
        _ => None,
    }
}

/// Puts `ESC` in front of `bytes` when `meta` is true.
fn with_meta_prefix(mut bytes: Vec<u8>, meta: bool) -> Vec<u8> {
    if meta {
        bytes.insert(0, 0x1b);
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Shorthand for a keystroke with no modifiers.
    fn key<'a>(key: &'a str, text: Option<&'a str>) -> KeyInput<'a> {
        KeyInput {
            key,
            text,
            ctrl: false,
            alt: false,
            shift: false,
        }
    }

    #[test]
    fn plain_text_is_sent_as_is() {
        let bytes = encode_key(&key("a", Some("a")), KeyModes::default());
        assert_eq!(bytes.as_deref(), Some(b"a".as_slice()));
    }

    #[test]
    fn ctrl_c_sends_byte_3() {
        let input = KeyInput {
            ctrl: true,
            ..key("c", None)
        };
        assert_eq!(encode_key(&input, KeyModes::default()), Some(vec![3]));
    }

    #[test]
    fn arrows_respect_app_cursor_mode() {
        let normal = KeyModes::default();
        let app = KeyModes {
            app_cursor: true,
            ..normal
        };
        assert_eq!(
            encode_key(&key("up", None), normal),
            Some(b"\x1b[A".to_vec())
        );
        assert_eq!(encode_key(&key("up", None), app), Some(b"\x1bOA".to_vec()));
    }

    #[test]
    fn ctrl_right_includes_modifier_code() {
        let input = KeyInput {
            ctrl: true,
            ..key("right", None)
        };
        assert_eq!(
            encode_key(&input, KeyModes::default()),
            Some(b"\x1b[1;5C".to_vec())
        );
    }

    #[test]
    fn option_types_layout_characters_by_default() {
        // Option+ò on an Italian Mac types "@": it must reach the shell as "@".
        let input = KeyInput {
            alt: true,
            ..key("ò", Some("@"))
        };
        assert_eq!(encode_key(&input, KeyModes::default()), Some(b"@".to_vec()));
    }

    #[test]
    fn alt_as_meta_sends_escape_prefix() {
        let input = KeyInput {
            alt: true,
            ..key("b", Some("∫"))
        };
        let modes = KeyModes {
            alt_is_meta: true,
            ..KeyModes::default()
        };
        assert_eq!(encode_key(&input, modes), Some(b"\x1bb".to_vec()));
    }
}
