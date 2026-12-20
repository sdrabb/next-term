//! Colour theme and colour resolution.
//!
//! Terminal programs ask for colours in several ways:
//! - one of the 16 standard "named" colours (red, bright blue, ...),
//! - an index into the 256-colour palette,
//! - an exact 24-bit RGB value ("true colour").
//!
//! [`Theme::resolve`] turns any of those into a concrete [`Rgb`] that the UI
//! can draw.

use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::{Color, NamedColor};

/// A 24-bit colour. Our own type, so the UI doesn't depend on Alacritty's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    /// Builds a colour from a `0xRRGGBB` number, e.g. `Rgb::hex(0x1e1e2e)`.
    pub const fn hex(value: u32) -> Self {
        Self {
            r: (value >> 16) as u8,
            g: (value >> 8) as u8,
            b: value as u8,
        }
    }

    /// Returns this colour packed as `0xRRGGBB`.
    pub const fn to_hex(self) -> u32 {
        ((self.r as u32) << 16) | ((self.g as u32) << 8) | self.b as u32
    }

    /// Scales brightness by `factor` (0.0 = black, 1.0 = unchanged).
    /// Used for "dim" text.
    fn scaled(self, factor: f32) -> Self {
        let scale = |c: u8| (c as f32 * factor).round().clamp(0.0, 255.0) as u8;
        Self {
            r: scale(self.r),
            g: scale(self.g),
            b: scale(self.b),
        }
    }
}

/// The colours a terminal draws with when the program doesn't override them.
#[derive(Debug, Clone)]
pub struct Theme {
    /// Default text colour.
    pub foreground: Rgb,
    /// Default background colour.
    pub background: Rgb,
    /// Colour of the text cursor.
    pub cursor: Rgb,
    /// Background of selected text.
    pub selection: Rgb,
    /// The 16 standard colours: black, red, green, yellow, blue, magenta,
    /// cyan, white, then the bright version of each in the same order.
    pub ansi: [Rgb; 16],
}

impl Default for Theme {
    /// A dark theme with soft, readable colours.
    fn default() -> Self {
        Self {
            foreground: Rgb::hex(0xcdd6f4),
            background: Rgb::hex(0x1e1e2e),
            cursor: Rgb::hex(0xf5e0dc),
            selection: Rgb::hex(0x45475a),
            ansi: [
                Rgb::hex(0x45475a), // black
                Rgb::hex(0xf38ba8), // red
                Rgb::hex(0xa6e3a1), // green
                Rgb::hex(0xf9e2af), // yellow
                Rgb::hex(0x89b4fa), // blue
                Rgb::hex(0xf5c2e7), // magenta
                Rgb::hex(0x94e2d5), // cyan
                Rgb::hex(0xbac2de), // white
                Rgb::hex(0x585b70), // bright black
                Rgb::hex(0xf38ba8), // bright red
                Rgb::hex(0xa6e3a1), // bright green
                Rgb::hex(0xf9e2af), // bright yellow
                Rgb::hex(0x89b4fa), // bright blue
                Rgb::hex(0xf5c2e7), // bright magenta
                Rgb::hex(0x94e2d5), // bright cyan
                Rgb::hex(0xa6adc8), // bright white
            ],
        }
    }
}

/// How much darker "dim" text is than normal text.
const DIM_FACTOR: f32 = 0.66;

impl Theme {
    /// Turns a terminal colour into RGB.
    ///
    /// `overrides` holds colours the running program changed with escape
    /// sequences (for example OSC 4 to redefine palette entries); those win
    /// over the theme.
    pub fn resolve(&self, color: Color, overrides: &Colors) -> Rgb {
        match color {
            Color::Spec(rgb) => Rgb {
                r: rgb.r,
                g: rgb.g,
                b: rgb.b,
            },
            Color::Named(named) => self.resolve_named(named, overrides),
            Color::Indexed(index) => self.resolve_indexed(index, overrides),
        }
    }

    /// Resolves one of the named colours, including the special
    /// foreground/background/cursor entries and their dim variants.
    fn resolve_named(&self, named: NamedColor, overrides: &Colors) -> Rgb {
        if let Some(rgb) = overrides[named] {
            return Rgb {
                r: rgb.r,
                g: rgb.g,
                b: rgb.b,
            };
        }
        // `NamedColor` values 0..=15 are the 16 standard colours.
        let index = named as usize;
        if index < 16 {
            return self.ansi[index];
        }
        match named {
            NamedColor::Foreground | NamedColor::BrightForeground => self.foreground,
            NamedColor::Background => self.background,
            NamedColor::Cursor => self.cursor,
            NamedColor::DimForeground => self.foreground.scaled(DIM_FACTOR),
            // The eight dim colours (DimBlack..=DimWhite) follow Cursor in the
            // enum, in the same order as the normal colours.
            dim => {
                let offset = dim as usize - NamedColor::DimBlack as usize;
                self.ansi[offset.min(7)].scaled(DIM_FACTOR)
            }
        }
    }

    /// Resolves an entry of the 256-colour palette.
    ///
    /// - 0–15: the 16 standard colours.
    /// - 16–231: a 6×6×6 colour cube.
    /// - 232–255: 24 shades of grey.
    fn resolve_indexed(&self, index: u8, overrides: &Colors) -> Rgb {
        if let Some(rgb) = overrides[index as usize] {
            return Rgb {
                r: rgb.r,
                g: rgb.g,
                b: rgb.b,
            };
        }
        match index {
            0..=15 => self.ansi[index as usize],
            16..=231 => {
                // Standard xterm cube: each channel takes one of six levels.
                const LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];
                let cube = index - 16;
                Rgb {
                    r: LEVELS[(cube / 36) as usize],
                    g: LEVELS[((cube / 6) % 6) as usize],
                    b: LEVELS[(cube % 6) as usize],
                }
            }
            232..=255 => {
                let level = 8 + (index - 232) * 10;
                Rgb {
                    r: level,
                    g: level,
                    b: level,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_round_trips() {
        assert_eq!(Rgb::hex(0x12ab34).to_hex(), 0x12ab34);
    }

    #[test]
    fn palette_cube_and_greys() {
        let theme = Theme::default();
        let none = Colors::default();
        // Index 196 is pure red in the xterm cube.
        assert_eq!(
            theme.resolve(Color::Indexed(196), &none),
            Rgb::hex(0xff0000)
        );
        // Index 232 is the darkest grey.
        assert_eq!(
            theme.resolve(Color::Indexed(232), &none),
            Rgb::hex(0x080808)
        );
        // Indices below 16 use the theme.
        assert_eq!(theme.resolve(Color::Indexed(1), &none), theme.ansi[1]);
    }

    #[test]
    fn named_specials_use_theme() {
        let theme = Theme::default();
        let none = Colors::default();
        let fg = theme.resolve(Color::Named(NamedColor::Foreground), &none);
        assert_eq!(fg, theme.foreground);
    }
}
