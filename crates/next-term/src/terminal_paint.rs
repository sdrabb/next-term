//! Drawing a terminal screen.
//!
//! A terminal is a grid of equally sized cells. We draw it one row at a time
//! in three passes:
//! 1. **Backgrounds:** one rectangle per run of cells sharing a non-default
//!    background colour (the default is already the pane's fill).
//! 2. **Cursor:** a block, bar or underline at the cursor's cell.
//! 3. **Text:** the whole row is shaped as one line of text made of "runs"
//!    (stretches with the same colour and style). Shaping per row instead
//!    of per cell is much faster, and GPUI caches rows that didn't change
//!    between frames, so a mostly static screen costs almost nothing.
//!
//! To keep every character on the grid, rows are shaped with a forced
//! advance of exactly one cell width per character.

use gpui::{
    App, Bounds, Font, FontStyle, FontWeight, Hsla, Pixels, Point, SharedString, Size,
    StrikethroughStyle, TextAlign, TextRun, UnderlineStyle, Window, fill, font, outline, point, px,
    rgb, size,
};
use nt_terminal::{CellSnapshot, CellStyle, CursorShape, Rgb, Snapshot, TerminalSize};

/// Thickness of the bar and underline cursors and of text decorations.
const LINE_THICKNESS: Pixels = px(2.0);

/// The font settings a terminal is drawn with.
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
    /// The GPUI font for text with the given style.
    fn font_for(&self, style: CellStyle) -> Font {
        let mut result = font(self.family.clone());
        if style.bold {
            result.weight = FontWeight::BOLD;
        }
        if style.italic {
            result.style = FontStyle::Italic;
        }
        result
    }
}

/// The size of one character cell in pixels.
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
            height: font_settings.size * font_settings.line_height,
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

/// Converts a terminal colour into GPUI's colour type.
pub fn to_hsla(color: Rgb) -> Hsla {
    rgb(color.to_hex()).into()
}

/// Draws `snapshot` with its top-left corner at `origin`.
///
/// `is_focused` selects a solid cursor (focused) or a hollow one (not
/// focused), so it's clear which pane receives typing.
pub fn paint(
    snapshot: &Snapshot,
    origin: Point<Pixels>,
    font_settings: &FontSettings,
    metrics: CellMetrics,
    is_focused: bool,
    window: &mut Window,
    cx: &mut App,
) {
    for row in 0..snapshot.rows {
        let cells = snapshot.row(row);
        let row_origin = point(origin.x, origin.y + metrics.height * row as f32);

        paint_backgrounds(cells, snapshot.background, row_origin, metrics, window);

        // The cursor goes above the backgrounds but below the text.
        let cursor_column = snapshot
            .cursor
            .filter(|cursor| cursor.row == row)
            .map(|cursor| {
                paint_cursor(
                    cursor.shape,
                    cursor.column,
                    snapshot,
                    row_origin,
                    metrics,
                    is_focused,
                    window,
                );
                cursor.column
            });

        // Text under a solid block cursor is drawn in the background colour
        // so it stays readable on top of the cursor.
        let inverted_column = cursor_column
            .filter(|_| is_focused && snapshot.cursor.map(|c| c.shape) == Some(CursorShape::Block));
        paint_text(
            cells,
            inverted_column,
            snapshot.background,
            row_origin,
            font_settings,
            metrics,
            window,
            cx,
        );
    }
}

/// Pass 1: fills runs of cells whose background differs from the default.
fn paint_backgrounds(
    cells: &[CellSnapshot],
    default_background: Rgb,
    row_origin: Point<Pixels>,
    metrics: CellMetrics,
    window: &mut Window,
) {
    let mut column = 0;
    while column < cells.len() {
        let color = cells[column].bg;
        // Find where this run of identical backgrounds ends.
        let run_end = cells[column..]
            .iter()
            .position(|cell| cell.bg != color)
            .map_or(cells.len(), |offset| column + offset);

        if color != default_background {
            let bounds = Bounds::new(
                point(row_origin.x + metrics.width * column as f32, row_origin.y),
                size(metrics.width * (run_end - column) as f32, metrics.height),
            );
            window.paint_quad(fill(bounds, to_hsla(color)));
        }
        column = run_end;
    }
}

/// Pass 2: draws the cursor in the requested shape.
fn paint_cursor(
    shape: CursorShape,
    column: usize,
    snapshot: &Snapshot,
    row_origin: Point<Pixels>,
    metrics: CellMetrics,
    is_focused: bool,
    window: &mut Window,
) {
    let color = to_hsla(snapshot.cursor_color);
    let cell_origin = point(row_origin.x + metrics.width * column as f32, row_origin.y);
    let cell = Bounds::new(cell_origin, size(metrics.width, metrics.height));

    let quad = match shape {
        CursorShape::Block if is_focused => fill(cell, color),
        // An unfocused pane shows an outline, whatever the shape.
        _ if !is_focused => outline(cell, color, Default::default()),
        CursorShape::Beam => fill(
            Bounds::new(cell_origin, size(LINE_THICKNESS, metrics.height)),
            color,
        ),
        CursorShape::Underline => fill(
            Bounds::new(
                point(
                    cell_origin.x,
                    cell_origin.y + metrics.height - LINE_THICKNESS,
                ),
                size(metrics.width, LINE_THICKNESS),
            ),
            color,
        ),
        CursorShape::Block => fill(cell, color),
    };
    window.paint_quad(quad);
}

/// Pass 3: shapes and draws a row of text.
#[allow(clippy::too_many_arguments)]
fn paint_text(
    cells: &[CellSnapshot],
    inverted_column: Option<usize>,
    background: Rgb,
    row_origin: Point<Pixels>,
    font_settings: &FontSettings,
    metrics: CellMetrics,
    window: &mut Window,
    cx: &mut App,
) {
    // Trailing blank cells draw nothing; skip them. We must keep the cell
    // under the cursor, though, or the inverted character would vanish.
    let last_visible = cells
        .iter()
        .rposition(|cell| cell.ch != ' ' || cell.style.underline || cell.style.strikethrough);
    let length = match (last_visible, inverted_column) {
        (Some(last), Some(cursor)) => last.max(cursor) + 1,
        (Some(last), None) => last + 1,
        (None, Some(cursor)) => cursor + 1,
        (None, None) => return, // Nothing to draw on this row.
    };

    let mut text = String::with_capacity(length);
    let mut runs: Vec<TextRun> = Vec::new();
    for (column, cell) in cells[..length].iter().enumerate() {
        let fg = if inverted_column == Some(column) {
            background
        } else {
            cell.fg
        };
        let start = text.len();
        text.push(cell.ch);
        let byte_len = text.len() - start;

        // Extend the previous run if this cell looks the same; otherwise
        // start a new run. Runs are measured in bytes of `text`.
        match runs.last_mut() {
            Some(run) if run_matches(run, fg, cell.style, font_settings) => run.len += byte_len,
            _ => runs.push(text_run(byte_len, fg, cell.style, font_settings)),
        }
    }

    let line = window.text_system().shape_line(
        text.into(),
        font_settings.size,
        &runs,
        // Every character advances exactly one cell.
        Some(metrics.width),
    );
    if let Err(error) = line.paint(
        row_origin,
        metrics.height,
        TextAlign::Left,
        None,
        window,
        cx,
    ) {
        log::warn!("failed to draw terminal text: {error:#}");
    }
}

/// A text run of `len` bytes drawn with the given colour and style.
fn text_run(len: usize, fg: Rgb, style: CellStyle, font_settings: &FontSettings) -> TextRun {
    let color = to_hsla(fg);
    TextRun {
        len,
        font: font_settings.font_for(style),
        color,
        background_color: None, // Backgrounds are painted separately (pass 1).
        underline: style.underline.then_some(UnderlineStyle {
            thickness: px(1.0),
            color: Some(color),
            wavy: false,
        }),
        strikethrough: style.strikethrough.then_some(StrikethroughStyle {
            thickness: px(1.0),
            color: Some(color),
        }),
    }
}

/// Whether a cell with this colour and style can join `run`.
fn run_matches(run: &TextRun, fg: Rgb, style: CellStyle, font_settings: &FontSettings) -> bool {
    run.color == to_hsla(fg)
        && run.font == font_settings.font_for(style)
        && run.underline.is_some() == style.underline
        && run.strikethrough.is_some() == style.strikethrough
}
