//! The "primary selection" of Linux desktops: text selected with the mouse
//! is at once ready to be pasted with the middle button, in any program,
//! apart from the Ctrl+C clipboard. macOS has none: there these do nothing.

use gpui::App;

/// Makes `text` what a middle click pastes. An empty one changes nothing: a
/// plain click mustn't lose what was selected before.
pub fn set(text: Option<String>, cx: &App) {
    let Some(text) = text.filter(|text| !text.is_empty()) else { return };
    #[cfg(target_os = "linux")]
    cx.write_to_primary(gpui::ClipboardItem::new_string(text));
    #[cfg(not(target_os = "linux"))]
    let _ = (text, cx);
}

/// The text selected last, in any program.
pub fn get(cx: &App) -> Option<String> {
    #[cfg(target_os = "linux")]
    return cx.read_from_primary()?.text().filter(|text| !text.is_empty());
    #[cfg(not(target_os = "linux"))]
    {
        let _ = cx;
        None
    }
}
