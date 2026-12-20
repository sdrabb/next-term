//! Colour themes for next-term.
//!
//! A [`Theme`] is a small set of colours by *role* (background, accent,
//! keyword, string, ...) plus the 16 terminal colours. Everything on screen
//! takes its colours from the active theme, so a theme only has to fill in
//! these roles.
//!
//! The built-in themes ([`THEMES`]) are the palettes of popular editor
//! themes. One theme is active at a time ([`current`], [`set_current`]);
//! the app redraws after switching. The choice is kept in an atomic so any
//! code can read it without passing it around.
//!
//! Colours are `0xRRGGBB` numbers. No UI code lives here.

use std::sync::atomic::{AtomicUsize, Ordering};

/// Interface colours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ui {
    /// Window and editor background.
    pub background: u32,
    /// Bars, sidebar, popups.
    pub surface: u32,
    /// Dividers, selections, faint marks.
    pub overlay: u32,
    /// Main text.
    pub text: u32,
    /// Secondary text (bars, file tree).
    pub subtext: u32,
    /// Hints, line numbers, comments-like text.
    pub muted: u32,
    /// Focus and highlights.
    pub accent: u32,
    /// A second highlight colour (the shown view, leader groups).
    pub accent_alt: u32,
    /// The text cursor.
    pub cursor: u32,
    /// The line the cursor is on.
    pub current_line: u32,
}

/// Syntax highlighting colours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Syntax {
    pub keyword: u32,
    pub function: u32,
    pub type_: u32,
    pub string: u32,
    /// Numbers and constants.
    pub constant: u32,
    pub comment: u32,
    /// Macros, escapes, special strings.
    pub special: u32,
    /// Operators, labels, links.
    pub operator: u32,
    /// Properties, parameters, modules.
    pub variable: u32,
    pub punctuation: u32,
}

/// Colours that carry a meaning: git changes, errors, broadcasting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Status {
    pub added: u32,
    pub modified: u32,
    /// Removed lines; also errors and the broadcast warning.
    pub removed: u32,
}

/// A complete theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Theme {
    /// Identifier used in settings and the session, e.g. `"dracula"`.
    pub name: &'static str,
    /// Name shown to people, e.g. `"Dracula"`.
    pub label: &'static str,
    /// Dark background (true) or light.
    pub dark: bool,
    pub ui: Ui,
    pub syntax: Syntax,
    pub status: Status,
    /// Terminal colours: black, red, green, yellow, blue, magenta, cyan,
    /// white, then the bright version of each.
    pub ansi: [u32; 16],
}

impl Theme {
    /// Background for added lines in the diff view (a tint of green).
    pub fn added_background(&self) -> u32 {
        mix(self.ui.background, self.status.added, 0.18)
    }

    /// Background for removed lines in the diff view (a tint of red).
    pub fn removed_background(&self) -> u32 {
        mix(self.ui.background, self.status.removed, 0.18)
    }
}

/// Blends colour `a` towards colour `b` by `amount` (0.0 = a, 1.0 = b).
pub fn mix(a: u32, b: u32, amount: f32) -> u32 {
    let channel = |shift: u32| {
        let from = ((a >> shift) & 0xff) as f32;
        let to = ((b >> shift) & 0xff) as f32;
        ((from + (to - from) * amount).round() as u32) << shift
    };
    channel(16) | channel(8) | channel(0)
}

// ----- The active theme ----------------------------------------------------------

/// Index into [`THEMES`] of the active theme.
static CURRENT: AtomicUsize = AtomicUsize::new(0);

/// The active theme.
pub fn current() -> &'static Theme {
    &THEMES[CURRENT.load(Ordering::Relaxed).min(THEMES.len() - 1)]
}

/// Makes the theme called `name` active. Returns false (changing nothing)
/// if there's no such theme.
pub fn set_current(name: &str) -> bool {
    match THEMES.iter().position(|theme| theme.name == name) {
        Some(index) => {
            CURRENT.store(index, Ordering::Relaxed);
            true
        }
        None => false,
    }
}

/// The theme after the active one (wrapping around), for "next theme".
pub fn next() -> &'static Theme {
    let index = (CURRENT.load(Ordering::Relaxed) + 1) % THEMES.len();
    &THEMES[index]
}

/// The theme called `name`, if there is one.
pub fn find(name: &str) -> Option<&'static Theme> {
    THEMES.iter().find(|theme| theme.name == name)
}

// ----- Built-in themes --------------------------------------------------------------
//
// Each is the published palette of the theme it's named after, mapped onto
// our roles. The first one is the default.

/// Every built-in theme; the first is the default.
pub static THEMES: [Theme; 10] = [
    CATPPUCCIN_MOCHA,
    CATPPUCCIN_LATTE,
    DRACULA,
    GRUVBOX_DARK,
    NORD,
    ONE_DARK,
    SOLARIZED_DARK,
    SOLARIZED_LIGHT,
    SPACEMACS_DARK,
    TOKYO_NIGHT,
];

const CATPPUCCIN_MOCHA: Theme = Theme {
    name: "catppuccin-mocha",
    label: "Catppuccin Mocha",
    dark: true,
    ui: Ui {
        background: 0x1e1e2e,
        surface: 0x313244,
        overlay: 0x45475a,
        text: 0xcdd6f4,
        subtext: 0xa6adc8,
        muted: 0x7f849c,
        accent: 0x89b4fa,
        accent_alt: 0xcba6f7,
        cursor: 0xf5e0dc,
        current_line: 0x2a2b3d,
    },
    syntax: Syntax {
        keyword: 0xcba6f7,
        function: 0x89b4fa,
        type_: 0xf9e2af,
        string: 0xa6e3a1,
        constant: 0xfab387,
        comment: 0x7f849c,
        special: 0xf5c2e7,
        operator: 0x89dceb,
        variable: 0xb4befe,
        punctuation: 0x9399b2,
    },
    status: Status {
        added: 0xa6e3a1,
        modified: 0x89b4fa,
        removed: 0xf38ba8,
    },
    ansi: [
        0x45475a, 0xf38ba8, 0xa6e3a1, 0xf9e2af, 0x89b4fa, 0xf5c2e7, 0x94e2d5, 0xbac2de, //
        0x585b70, 0xf38ba8, 0xa6e3a1, 0xf9e2af, 0x89b4fa, 0xf5c2e7, 0x94e2d5, 0xa6adc8,
    ],
};

const CATPPUCCIN_LATTE: Theme = Theme {
    name: "catppuccin-latte",
    label: "Catppuccin Latte (light)",
    dark: false,
    ui: Ui {
        background: 0xeff1f5,
        surface: 0xdce0e8,
        overlay: 0xbcc0cc,
        text: 0x4c4f69,
        subtext: 0x5c5f77,
        muted: 0x8c8fa1,
        accent: 0x1e66f5,
        accent_alt: 0x8839ef,
        cursor: 0xdc8a78,
        current_line: 0xe6e9ef,
    },
    syntax: Syntax {
        keyword: 0x8839ef,
        function: 0x1e66f5,
        type_: 0xdf8e1d,
        string: 0x40a02b,
        constant: 0xfe640b,
        comment: 0x8c8fa1,
        special: 0xea76cb,
        operator: 0x04a5e5,
        variable: 0x7287fd,
        punctuation: 0x7c7f93,
    },
    status: Status {
        added: 0x40a02b,
        modified: 0x1e66f5,
        removed: 0xd20f39,
    },
    ansi: [
        0x5c5f77, 0xd20f39, 0x40a02b, 0xdf8e1d, 0x1e66f5, 0xea76cb, 0x179299, 0xacb0be, //
        0x6c6f85, 0xd20f39, 0x40a02b, 0xdf8e1d, 0x1e66f5, 0xea76cb, 0x179299, 0xbcc0cc,
    ],
};

const DRACULA: Theme = Theme {
    name: "dracula",
    label: "Dracula",
    dark: true,
    ui: Ui {
        background: 0x282a36,
        surface: 0x343746,
        overlay: 0x44475a,
        text: 0xf8f8f2,
        subtext: 0xbfbfbf,
        muted: 0x6272a4,
        accent: 0xbd93f9,
        accent_alt: 0xff79c6,
        cursor: 0xf8f8f2,
        current_line: 0x313343,
    },
    syntax: Syntax {
        keyword: 0xff79c6,
        function: 0x50fa7b,
        type_: 0x8be9fd,
        string: 0xf1fa8c,
        constant: 0xbd93f9,
        comment: 0x6272a4,
        special: 0xffb86c,
        operator: 0xff79c6,
        variable: 0xf8f8f2,
        punctuation: 0xbfbfbf,
    },
    status: Status {
        added: 0x50fa7b,
        modified: 0x8be9fd,
        removed: 0xff5555,
    },
    ansi: [
        0x21222c, 0xff5555, 0x50fa7b, 0xf1fa8c, 0xbd93f9, 0xff79c6, 0x8be9fd, 0xf8f8f2, //
        0x6272a4, 0xff6e6e, 0x69ff94, 0xffffa5, 0xd6acff, 0xff92df, 0xa4ffff, 0xffffff,
    ],
};

const GRUVBOX_DARK: Theme = Theme {
    name: "gruvbox-dark",
    label: "Gruvbox Dark",
    dark: true,
    ui: Ui {
        background: 0x282828,
        surface: 0x3c3836,
        overlay: 0x504945,
        text: 0xebdbb2,
        subtext: 0xd5c4a1,
        muted: 0x928374,
        accent: 0xfabd2f,
        accent_alt: 0x83a598,
        cursor: 0xebdbb2,
        current_line: 0x32302f,
    },
    syntax: Syntax {
        keyword: 0xfb4934,
        function: 0xb8bb26,
        type_: 0xfabd2f,
        string: 0xb8bb26,
        constant: 0xd3869b,
        comment: 0x928374,
        special: 0xfe8019,
        operator: 0x8ec07c,
        variable: 0x83a598,
        punctuation: 0xa89984,
    },
    status: Status {
        added: 0xb8bb26,
        modified: 0x83a598,
        removed: 0xfb4934,
    },
    ansi: [
        0x282828, 0xcc241d, 0x98971a, 0xd79921, 0x458588, 0xb16286, 0x689d6a, 0xa89984, //
        0x928374, 0xfb4934, 0xb8bb26, 0xfabd2f, 0x83a598, 0xd3869b, 0x8ec07c, 0xebdbb2,
    ],
};

const NORD: Theme = Theme {
    name: "nord",
    label: "Nord",
    dark: true,
    ui: Ui {
        background: 0x2e3440,
        surface: 0x3b4252,
        overlay: 0x434c5e,
        text: 0xd8dee9,
        subtext: 0xe5e9f0,
        muted: 0x616e88,
        accent: 0x88c0d0,
        accent_alt: 0xb48ead,
        cursor: 0xd8dee9,
        current_line: 0x353b49,
    },
    syntax: Syntax {
        keyword: 0x81a1c1,
        function: 0x88c0d0,
        type_: 0x8fbcbb,
        string: 0xa3be8c,
        constant: 0xb48ead,
        comment: 0x616e88,
        special: 0xebcb8b,
        operator: 0x81a1c1,
        variable: 0xd8dee9,
        punctuation: 0xeceff4,
    },
    status: Status {
        added: 0xa3be8c,
        modified: 0xebcb8b,
        removed: 0xbf616a,
    },
    ansi: [
        0x3b4252, 0xbf616a, 0xa3be8c, 0xebcb8b, 0x81a1c1, 0xb48ead, 0x88c0d0, 0xe5e9f0, //
        0x4c566a, 0xbf616a, 0xa3be8c, 0xebcb8b, 0x81a1c1, 0xb48ead, 0x8fbcbb, 0xeceff4,
    ],
};

const ONE_DARK: Theme = Theme {
    name: "one-dark",
    label: "One Dark",
    dark: true,
    ui: Ui {
        background: 0x282c34,
        surface: 0x21252b,
        overlay: 0x3e4451,
        text: 0xabb2bf,
        subtext: 0x9da5b4,
        muted: 0x5c6370,
        accent: 0x61afef,
        accent_alt: 0xc678dd,
        cursor: 0x528bff,
        current_line: 0x2c313c,
    },
    syntax: Syntax {
        keyword: 0xc678dd,
        function: 0x61afef,
        type_: 0xe5c07b,
        string: 0x98c379,
        constant: 0xd19a66,
        comment: 0x5c6370,
        special: 0x56b6c2,
        operator: 0x56b6c2,
        variable: 0xe06c75,
        punctuation: 0xabb2bf,
    },
    status: Status {
        added: 0x98c379,
        modified: 0xe5c07b,
        removed: 0xe06c75,
    },
    ansi: [
        0x282c34, 0xe06c75, 0x98c379, 0xe5c07b, 0x61afef, 0xc678dd, 0x56b6c2, 0xabb2bf, //
        0x5c6370, 0xe06c75, 0x98c379, 0xe5c07b, 0x61afef, 0xc678dd, 0x56b6c2, 0xffffff,
    ],
};

const SOLARIZED_DARK: Theme = Theme {
    name: "solarized-dark",
    label: "Solarized Dark",
    dark: true,
    ui: Ui {
        background: 0x002b36,
        surface: 0x073642,
        overlay: 0x0f4a58,
        text: 0x839496,
        subtext: 0x93a1a1,
        muted: 0x586e75,
        accent: 0x268bd2,
        accent_alt: 0x6c71c4,
        cursor: 0x93a1a1,
        current_line: 0x04313c,
    },
    syntax: Syntax {
        keyword: 0x859900,
        function: 0x268bd2,
        type_: 0xb58900,
        string: 0x2aa198,
        constant: 0xd33682,
        comment: 0x586e75,
        special: 0xcb4b16,
        operator: 0x859900,
        variable: 0x6c71c4,
        punctuation: 0x839496,
    },
    status: Status {
        added: 0x859900,
        modified: 0xb58900,
        removed: 0xdc322f,
    },
    ansi: [
        0x073642, 0xdc322f, 0x859900, 0xb58900, 0x268bd2, 0xd33682, 0x2aa198, 0xeee8d5, //
        0x586e75, 0xcb4b16, 0x859900, 0xb58900, 0x268bd2, 0x6c71c4, 0x2aa198, 0xfdf6e3,
    ],
};

const SOLARIZED_LIGHT: Theme = Theme {
    name: "solarized-light",
    label: "Solarized Light",
    dark: false,
    ui: Ui {
        background: 0xfdf6e3,
        surface: 0xeee8d5,
        overlay: 0xd9d2bf,
        text: 0x586e75,
        subtext: 0x657b83,
        muted: 0x93a1a1,
        accent: 0x268bd2,
        accent_alt: 0x6c71c4,
        cursor: 0x586e75,
        current_line: 0xf5efdc,
    },
    syntax: SOLARIZED_DARK.syntax,
    status: SOLARIZED_DARK.status,
    ansi: [
        0x073642, 0xdc322f, 0x859900, 0xb58900, 0x268bd2, 0xd33682, 0x2aa198, 0xeee8d5, //
        0x586e75, 0xcb4b16, 0x859900, 0xb58900, 0x268bd2, 0x6c71c4, 0x2aa198, 0x93a1a1,
    ],
};

const SPACEMACS_DARK: Theme = Theme {
    name: "spacemacs-dark",
    label: "Spacemacs Dark",
    dark: true,
    ui: Ui {
        background: 0x292b2e,
        surface: 0x222226,
        overlay: 0x444155,
        text: 0xb2b2b2,
        subtext: 0xa0a0a0,
        muted: 0x686868,
        accent: 0x4f97d7,
        accent_alt: 0xbc6ec5,
        cursor: 0xe3dedd,
        current_line: 0x2f2b33,
    },
    syntax: Syntax {
        keyword: 0x4f97d7,
        function: 0xbc6ec5,
        type_: 0xce537a,
        string: 0x2d9574,
        constant: 0xa45bad,
        comment: 0x2aa1ae,
        special: 0xb1951d,
        operator: 0x7590db,
        variable: 0x7590db,
        punctuation: 0x9a9aba,
    },
    status: Status {
        added: 0x67b11d,
        modified: 0x4f97d7,
        removed: 0xf2241f,
    },
    ansi: [
        0x0a0814, 0xf2241f, 0x67b11d, 0xb1951d, 0x4f97d7, 0xa31db1, 0x28def0, 0xb2b2b2, //
        0x686868, 0xf2241f, 0x67b11d, 0xb1951d, 0x4f97d7, 0xa31db1, 0x28def0, 0xe3dedd,
    ],
};

const TOKYO_NIGHT: Theme = Theme {
    name: "tokyo-night",
    label: "Tokyo Night",
    dark: true,
    ui: Ui {
        background: 0x1a1b26,
        surface: 0x24283b,
        overlay: 0x414868,
        text: 0xc0caf5,
        subtext: 0xa9b1d6,
        muted: 0x565f89,
        accent: 0x7aa2f7,
        accent_alt: 0xbb9af7,
        cursor: 0xc0caf5,
        current_line: 0x292e42,
    },
    syntax: Syntax {
        keyword: 0xbb9af7,
        function: 0x7aa2f7,
        type_: 0x2ac3de,
        string: 0x9ece6a,
        constant: 0xff9e64,
        comment: 0x565f89,
        special: 0xe0af68,
        operator: 0x89ddff,
        variable: 0x73daca,
        punctuation: 0xa9b1d6,
    },
    status: Status {
        added: 0x9ece6a,
        modified: 0x7aa2f7,
        removed: 0xf7768e,
    },
    ansi: [
        0x15161e, 0xf7768e, 0x9ece6a, 0xe0af68, 0x7aa2f7, 0xbb9af7, 0x7dcfff, 0xa9b1d6, //
        0x414868, 0xf7768e, 0x9ece6a, 0xe0af68, 0x7aa2f7, 0xbb9af7, 0x7dcfff, 0xc0caf5,
    ],
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_unique_and_findable() {
        for (index, theme) in THEMES.iter().enumerate() {
            assert!(
                THEMES[index + 1..]
                    .iter()
                    .all(|other| other.name != theme.name)
            );
            assert_eq!(find(theme.name), Some(theme));
        }
        assert_eq!(find("no-such-theme"), None);
    }

    #[test]
    fn switching_themes() {
        assert!(set_current("dracula"));
        assert_eq!(current().name, "dracula");
        assert_eq!(next().name, "gruvbox-dark");
        assert!(!set_current("no-such-theme"));
        assert_eq!(current().name, "dracula");
        assert!(set_current(THEMES[0].name));
    }

    #[test]
    fn text_contrasts_with_background() {
        // A sanity check on the palettes: text must differ clearly from the
        // background (sum of channel differences).
        let distance = |a: u32, b: u32| {
            [16, 8, 0]
                .iter()
                .map(|shift| (((a >> shift) & 0xff) as i32 - ((b >> shift) & 0xff) as i32).abs())
                .sum::<i32>()
        };
        for theme in &THEMES {
            assert!(
                distance(theme.ui.text, theme.ui.background) > 200,
                "{} text is too close to its background",
                theme.name
            );
        }
    }

    #[test]
    fn mixing_colours() {
        assert_eq!(mix(0x000000, 0xffffff, 0.0), 0x000000);
        assert_eq!(mix(0x000000, 0xffffff, 1.0), 0xffffff);
        assert_eq!(mix(0x000000, 0x204060, 0.5), 0x102030);
    }
}
