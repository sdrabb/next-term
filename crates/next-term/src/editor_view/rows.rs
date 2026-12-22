//! The editor's rows. Usually row N shows line N; while a change is open
//! (see `change.rs`), the lines it replaced are shown too, above the ones
//! that replaced them, and everything below is further down.

/// What a row shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Row {
    /// A line of the file.
    Line(usize),
    /// An empty row, making room for the change's buttons.
    Room,
    /// One of the lines the change replaced, by index.
    Old(usize),
    /// "37 more lines".
    More,
}

/// Where the rows that aren't lines of the file are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct Rows {
    /// The line they're above.
    pub at: usize,
    pub room: usize,
    pub old: usize,
    pub more: bool,
}

impl Rows {
    /// How many rows aren't lines of the file.
    pub fn extra(&self) -> usize {
        self.room + self.old + usize::from(self.more)
    }

    /// The row line `line` is on.
    pub fn row_of(&self, line: usize) -> usize {
        if line >= self.at { line + self.extra() } else { line }
    }

    pub fn get(&self, row: usize) -> Row {
        let Some(inside) = row.checked_sub(self.at) else { return Row::Line(row) };
        if inside < self.room {
            Row::Room
        } else if inside < self.room + self.old {
            Row::Old(inside - self.room)
        } else if inside < self.extra() {
            Row::More
        } else {
            Row::Line(row - self.extra())
        }
    }

    /// The first line on row `row` or below it.
    pub fn line_from(&self, row: usize) -> usize {
        match self.get(row) {
            Row::Line(line) => line,
            _ => self.at,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_a_change_rows_are_lines() {
        let rows = Rows::default();
        assert_eq!((rows.row_of(0), rows.row_of(7)), (0, 7));
        assert_eq!((rows.get(0), rows.get(7)), (Row::Line(0), Row::Line(7)));
    }

    #[test]
    fn old_lines_push_down_the_ones_below() {
        let rows = Rows { at: 2, room: 1, old: 2, more: true };
        let shown: Vec<Row> = (0..8).map(|row| rows.get(row)).collect();
        assert_eq!(
            shown,
            [Row::Line(0), Row::Line(1), Row::Room, Row::Old(0), Row::Old(1), Row::More, Row::Line(2), Row::Line(3)]
        );
        for line in 0..5 {
            assert_eq!(rows.get(rows.row_of(line)), Row::Line(line));
        }
        assert_eq!(rows.line_from(1), 1);
        assert_eq!(rows.line_from(3), 2);
    }
}
