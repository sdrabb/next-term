//! Log highlighting in terminals: lines of output that look like a log
//! (`journalctl`, `dmesg`, syslog, anything starting with a time) get the
//! editor's log colours.
//!
//! Only text the program printed in the default colour is coloured, so
//! programs that colour their own output (journalctl's red errors, `ls`)
//! look as they meant. A long line wrapped over several rows is
//! highlighted as one line.

use nt_terminal::{Rgb, Snapshot};

use crate::syntax_theme;

/// Colours the log lines of `snapshot`.
pub fn highlight(snapshot: &mut Snapshot) {
    let columns = snapshot.columns;
    let mut row = 0;
    while row < snapshot.rows {
        // The line: this row and the rows it wraps onto.
        let first = row;
        while row + 1 < snapshot.rows && snapshot.wraps[row] {
            row += 1;
        }
        let cells = first * columns..(row + 1) * columns;
        row += 1;

        // Its text, and the cell of each byte.
        let mut text = String::new();
        let mut cell_of = Vec::new();
        for index in cells {
            let ch = snapshot.cells[index].ch;
            text.push(ch);
            cell_of.extend(std::iter::repeat_n(index, ch.len_utf8()));
        }
        let Some(spans) = nt_syntax::log_line(text.trim_end()) else {
            continue;
        };
        for span in spans {
            let color = Rgb::hex(syntax_theme::color_hex(span.kind));
            let mut last = None;
            for &index in &cell_of[span.range] {
                let cell = &mut snapshot.cells[index];
                if last != Some(index) && cell.plain {
                    cell.fg = color;
                }
                last = Some(index);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nt_terminal::{CellSnapshot, CellStyle};

    /// A snapshot `columns` wide showing `rows`; `wraps` marks wrapped rows.
    fn screen(columns: usize, rows: &[&str], wraps: &[bool]) -> Snapshot {
        let blank = CellSnapshot { ch: ' ', fg: Rgb::hex(0xffffff), bg: Rgb::hex(0), style: CellStyle::default(), plain: true };
        let mut cells = vec![blank; columns * rows.len()];
        for (row, text) in rows.iter().enumerate() {
            for (column, ch) in text.chars().enumerate() {
                cells[row * columns + column].ch = ch;
            }
        }
        Snapshot {
            columns,
            rows: rows.len(),
            cells,
            cursor: None,
            background: Rgb::hex(0),
            cursor_color: Rgb::hex(0xffffff),
            history: 0,
            scrolled_up: 0,
            is_scrolled_back: false,
            wraps: wraps.to_vec(),
        }
    }

    fn fg(snapshot: &Snapshot, row: usize, column: usize) -> Rgb {
        snapshot.row(row)[column].fg
    }

    #[test]
    fn log_lines_are_coloured_and_other_output_is_not() {
        let white = Rgb::hex(0xffffff);
        let error = Rgb::hex(syntax_theme::color_hex(nt_syntax::HighlightKind::LogError));
        let time = Rgb::hex(syntax_theme::color_hex(nt_syntax::HighlightKind::Comment));
        let mut snapshot = screen(
            30,
            &[
                "$ journalctl -b",
                "Dec 16 10:23:46 box kernel: us",
                "b 1-1: error -71",
                "plain error here",
            ],
            &[false, true, false, false],
        );
        // The program coloured "kernel" itself.
        snapshot.cells[30 + 20].plain = false;
        highlight(&mut snapshot);
        assert_eq!(fg(&snapshot, 0, 2), white);
        assert_eq!(fg(&snapshot, 1, 0), time);
        assert_eq!(fg(&snapshot, 1, 20), white);
        // The error goes on in the wrapped row.
        assert_eq!(fg(&snapshot, 1, 28), error);
        assert_eq!(fg(&snapshot, 2, 10), error);
        // Not a log line: no time at its start.
        assert_eq!(fg(&snapshot, 3, 7), white);
    }
}
