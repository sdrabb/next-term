//! A plain, self-contained copy of what a terminal is showing.
//!
//! The terminal state is shared with the background thread that reads the
//! program's output, so it sits behind a lock. Drawing straight from it would
//! hold that lock for the whole frame and stall the program. Instead the UI
//! takes a [`Snapshot`]: we hold the lock only long enough to copy the
//! visible cells (with colours already resolved to RGB), then draw from the
//! copy at leisure.

use alacritty_terminal::Term;
use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::vte::ansi::{Color, CursorShape as AlacrittyCursorShape, NamedColor};

use crate::colors::{Rgb, Theme};

/// The visible screen of a terminal at one moment.
#[derive(Debug, Clone)]
pub struct Snapshot {
    /// Number of columns in each row.
    pub columns: usize,
    /// Number of visible rows.
    pub rows: usize,
    /// All visible cells, row by row: cell `(row, col)` is at
    /// `cells[row * columns + col]`.
    pub cells: Vec<CellSnapshot>,
    /// Where to draw the cursor, if it is visible.
    pub cursor: Option<CursorSnapshot>,
    /// The default background colour, for filling the area around the grid.
    pub background: Rgb,
    /// The colour to draw the cursor in.
    pub cursor_color: Rgb,
    /// Lines of history above the screen (none on the alternate screen).
    pub history: usize,
    /// How many lines up into the history the view is scrolled.
    pub scrolled_up: usize,
    /// True when the user has scrolled up into the history.
    pub is_scrolled_back: bool,
    /// For each visible row, whether its line goes on in the next row
    /// (a long line the terminal wrapped).
    pub wraps: Vec<bool>,
}

/// One character cell, ready to draw.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CellSnapshot {
    /// The character. A space for empty cells and for the second half of
    /// double-width characters (such as CJK or emoji).
    pub ch: char,
    /// Text colour (already swapped for "inverse" text).
    pub fg: Rgb,
    /// Background colour (already swapped for "inverse" text).
    pub bg: Rgb,
    /// Bold, italic and so on.
    pub style: CellStyle,
    /// True when the program left the text in the default colour, so the
    /// UI may colour it (log highlighting). Coloured output keeps its own.
    pub plain: bool,
}

/// Text attributes of a cell.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct CellStyle {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
}

/// Position and look of the text cursor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CursorSnapshot {
    /// Row in the visible screen (0 = top).
    pub row: usize,
    /// Column (0 = left).
    pub column: usize,
    /// The shape the program asked for.
    pub shape: CursorShape,
}

/// Cursor shapes a program can ask for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorShape {
    /// A filled box over the character.
    Block,
    /// A line under the character.
    Underline,
    /// A thin vertical bar before the character.
    Beam,
}

impl Snapshot {
    /// Copies the visible screen out of the terminal state.
    ///
    /// Called with the terminal lock held, so it does nothing but copy.
    pub(crate) fn capture<T: EventListener>(term: &Term<T>, theme: &Theme) -> Self {
        let content = term.renderable_content();
        let grid = term.grid();
        let columns = grid.columns();
        let rows = grid.screen_lines();
        let overrides = content.colors;
        let default_bg = theme.resolve(Color::Named(NamedColor::Background), overrides);

        // Start from a blank screen and fill in every cell the terminal
        // reports. Any cell it doesn't report stays blank.
        let blank = CellSnapshot {
            ch: ' ',
            fg: theme.foreground,
            bg: default_bg,
            style: CellStyle::default(),
            plain: true,
        };
        let mut wraps = vec![false; rows];
        let mut cells = vec![blank; columns * rows];

        // When scrolled back, line numbers go negative: line `-display_offset`
        // is the top of the screen. Adding the offset gives a 0-based row.
        let display_offset = content.display_offset as i32;
        // Copy the selection out before `display_iter` is consumed below.
        let selection = content.selection;

        for indexed in content.display_iter {
            let row = indexed.point.line.0 + display_offset;
            let column = indexed.point.column.0;
            if row < 0 || row as usize >= rows || column >= columns {
                continue;
            }
            let cell = &indexed.cell;
            let flags = cell.flags;

            if column + 1 == columns && flags.contains(Flags::WRAPLINE) {
                wraps[row as usize] = true;
            }
            let plain = matches!(cell.fg, Color::Named(NamedColor::Foreground))
                && !flags.intersects(Flags::INVERSE | Flags::HIDDEN | Flags::DIM);
            let mut fg = theme.resolve(cell.fg, overrides);
            let mut bg = theme.resolve(cell.bg, overrides);
            if flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
            }
            if flags.contains(Flags::HIDDEN) {
                fg = bg;
            }
            // Selected cells get the selection background.
            if selection.is_some_and(|range| range.contains(indexed.point)) {
                bg = theme.selection;
            }

            // The second half of a wide character holds no glyph of its own;
            // the wide glyph drawn in the previous cell spills over it.
            let is_spacer =
                flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER);
            let ch = if is_spacer { ' ' } else { cell.c };

            cells[row as usize * columns + column] = CellSnapshot {
                ch,
                fg,
                bg,
                style: CellStyle {
                    bold: flags.contains(Flags::BOLD),
                    italic: flags.contains(Flags::ITALIC),
                    underline: flags.intersects(Flags::ALL_UNDERLINES),
                    strikethrough: flags.contains(Flags::STRIKEOUT),
                },
                plain,
            };
        }

        let cursor = cursor_snapshot(&content.cursor, display_offset, rows, columns);

        Self {
            columns,
            rows,
            cells,
            cursor,
            background: default_bg,
            cursor_color: theme.cursor,
            history: grid.history_size(),
            scrolled_up: display_offset.max(0) as usize,
            is_scrolled_back: display_offset > 0,
            wraps,
        }
    }

    /// How many columns the visible rows use, up to the last cell that
    /// shows something (a character or a background).
    pub fn used_columns(&self) -> usize {
        let used = |row: usize| {
            self.row(row)
                .iter()
                .rposition(|cell| cell.ch != ' ' || cell.bg != self.background)
                .map_or(0, |last| last + 1)
        };
        (0..self.rows).map(used).max().unwrap_or(0)
    }

    /// The cells of one row, left to right.
    pub fn row(&self, row: usize) -> &[CellSnapshot] {
        let start = row * self.columns;
        &self.cells[start..start + self.columns]
    }
}

/// Converts Alacritty's cursor into ours, or `None` if it shouldn't be drawn
/// (hidden by the program, or scrolled out of view).
fn cursor_snapshot(
    cursor: &alacritty_terminal::term::RenderableCursor,
    display_offset: i32,
    rows: usize,
    columns: usize,
) -> Option<CursorSnapshot> {
    let shape = match cursor.shape {
        AlacrittyCursorShape::Hidden => return None,
        AlacrittyCursorShape::Underline => CursorShape::Underline,
        AlacrittyCursorShape::Beam => CursorShape::Beam,
        AlacrittyCursorShape::Block | AlacrittyCursorShape::HollowBlock => CursorShape::Block,
    };
    let row = cursor.point.line.0 + display_offset;
    let column = cursor.point.column.0;
    if row < 0 || row as usize >= rows || column >= columns {
        return None;
    }
    Some(CursorSnapshot {
        row: row as usize,
        column,
        shape,
    })
}
