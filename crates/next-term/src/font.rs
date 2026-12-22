//! Font settings and cell measurements shared by every view that draws
//! monospace text (terminals and the editor).

use gpui::{Pixels, SharedString, Size, Window, font, px};
use nt_config::Config;
use nt_terminal::TerminalSize;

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

/// The font of the interface by its name, for text that's bold or italic.
/// On Linux, GPUI's own name for it (`.SystemUIFont`) gives the first of
/// these there is, but always upright and plain.
pub fn interface_family(cx: &gpui::App) -> Option<SharedString> {
    if cfg!(target_os = "macos") {
        return None;
    }
    let there = cx.text_system().all_font_names();
    ["Helvetica", "Segoe UI", "Ubuntu", "Adwaita Sans", "Cantarell", "Noto Sans", "DejaVu Sans", "Arial"]
        .into_iter()
        .find(|name| there.iter().any(|other| other == name))
        .map(SharedString::from)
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

/// The size of one character cell of a monospace font, in pixels.
#[derive(Debug, Clone, Copy)]
pub struct CellMetrics {
    pub width: Pixels,
    pub height: Pixels,
}

impl CellMetrics {
    /// Measures the cell size for a font: as wide as the font's characters
    /// (monospace fonts have one width for all), as tall as a row.
    pub fn measure(font_settings: &FontSettings, window: &Window) -> Self {
        let text_system = window.text_system();
        let font_id = text_system.resolve_font(&font(font_settings.family.clone()));
        let width = text_system
            .advance(font_id, font_settings.size, 'm')
            .map(|advance| advance.width)
            // Typical monospace proportions, if the font can't be measured.
            .unwrap_or(font_settings.size * 0.6);
        Self {
            width,
            height: font_settings.row_height(),
        }
    }

    /// How many whole cells fit in an area of the given size.
    pub fn grid_size(&self, area: Size<Pixels>) -> TerminalSize {
        let columns = (f32::from(area.width) / f32::from(self.width)).floor();
        let rows = (f32::from(area.height) / f32::from(self.height)).floor();
        TerminalSize {
            columns: columns.clamp(1.0, u16::MAX as f32) as u16,
            rows: rows.clamp(1.0, u16::MAX as f32) as u16,
            cell_width: f32::from(self.width).round() as u16,
            cell_height: f32::from(self.height).round() as u16,
        }
    }
}
