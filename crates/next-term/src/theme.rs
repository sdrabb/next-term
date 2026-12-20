//! Bridges the active theme (`nt_theme`) to the parts of the app that keep
//! their own copy of colours: terminals.

use nt_terminal::Rgb;

/// The active theme as terminal colours.
pub fn terminal_theme() -> nt_terminal::Theme {
    let theme = nt_theme::current();
    nt_terminal::Theme {
        foreground: Rgb::hex(theme.ui.text),
        background: Rgb::hex(theme.ui.background),
        cursor: Rgb::hex(theme.ui.cursor),
        selection: Rgb::hex(theme.ui.overlay),
        ansi: theme.ansi.map(Rgb::hex),
    }
}
