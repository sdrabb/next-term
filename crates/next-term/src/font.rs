//! Font settings shared by every view that draws monospace text (terminals
//! and the file viewer).

use gpui::{Pixels, SharedString, px};
use nt_config::Config;

/// Which font to draw monospace text with, and how tall its rows are.
#[derive(Debug, Clone)]
pub struct FontSettings {
    /// Font family, e.g. "Menlo".
    pub family: SharedString,
    /// Font size.
    pub size: Pixels,
    /// Row height as a multiple of the font size.
    pub line_height: f32,
}

impl FontSettings {
    /// The font from the user's settings.
    pub fn from_config(config: &Config) -> Self {
        Self {
            family: config.font.family.clone().into(),
            size: px(config.font.size),
            line_height: config.font.line_height,
        }
    }

    /// Height of one row of text.
    pub fn row_height(&self) -> Pixels {
        self.size * self.line_height
    }
}
