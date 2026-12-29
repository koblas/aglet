//! Tables: rows of typed cells, and their text in aligned columns.

use crate::money::Money;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Left,
    Right,
}

#[derive(Clone, Copy, Debug)]
pub struct Column {
    pub name: &'static str,
    align: Align,
}

/// What a table holds in one place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cell {
    Empty,
    Text(String),
    /// A count or a quantity.
    Count(i64),
    Amount(Money),
    /// An amount that is printed with a `-`, also when it is zero.
    TakenOff(Money),
    /// A difference of amounts. In text it has a `+` when it is above zero.
    Change(Money),
}

#[derive(Clone, Debug)]
pub struct Table {
    pub columns: Vec<Column>,
    pub rows: Vec<Vec<Cell>>,
    /// The row that comes last in text and is left out elsewhere.
    pub total: Option<Vec<Cell>>,
}

/// A column aligned to the left.
pub const fn left(name: &'static str) -> Column {
    Column {
        name,
        align: Align::Left,
    }
}

/// A column aligned to the right.
pub const fn right(name: &'static str) -> Column {
    Column {
        name,
        align: Align::Right,
    }
}

impl Cell {
    pub fn text(value: impl ToString) -> Self {
        Self::Text(value.to_string())
    }

    /// How many things there are, as a count.
    pub fn len(things: usize) -> Self {
        Self::Count(things as i64)
    }

    /// The cell as a table in text shows it.
    fn shown(&self) -> String {
        match self {
            Self::Empty => "-".to_owned(),
            Self::Text(text) => text.clone(),
            Self::Count(count) => count.to_string(),
            Self::Amount(amount) => amount.to_string(),
            Self::TakenOff(amount) => format!("-{amount}"),
            Self::Change(change) => change.signed(),
        }
    }
}

impl Table {
    pub fn new(columns: impl Into<Vec<Column>>, rows: Vec<Vec<Cell>>) -> Self {
        Self {
            columns: columns.into(),
            rows,
            total: None,
        }
    }

    pub fn with_total(self, total: impl Into<Vec<Cell>>) -> Self {
        Self {
            total: Some(total.into()),
            ..self
        }
    }

    pub fn to_text(&self) -> String {
        let aligns: Vec<Align> = self.columns.iter().map(|column| column.align).collect();
        let header = self
            .columns
            .iter()
            .map(|column| column.name.to_owned())
            .collect();
        let cells = self.rows.iter().chain(&self.total);
        let mut rows: Vec<Vec<String>> = vec![header];
        rows.extend(cells.map(|row| row.iter().map(Cell::shown).collect()));
        align(&aligns, &rows)
    }
}

/// Lays rows out in columns as wide as their widest cell, with two spaces between them.
pub fn align(aligns: &[Align], rows: &[Vec<String>]) -> String {
    let width = |at: usize| {
        let cells = rows.iter().filter_map(|row| row.get(at));
        cells.map(|cell| cell.chars().count()).max().unwrap_or(0)
    };
    let columns: Vec<(Align, usize)> = aligns
        .iter()
        .enumerate()
        .map(|(at, align)| (*align, width(at)))
        .collect();
    let mut text = String::new();
    for row in rows {
        let padded = row
            .iter()
            .zip(&columns)
            .map(|(cell, (align, width))| match align {
                Align::Left => format!("{cell:<width$}"),
                Align::Right => format!("{cell:>width$}"),
            });
        let line = padded.collect::<Vec<_>>().join("  ");
        text.push_str(line.trim_end_matches(' '));
        text.push('\n');
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::money;

    #[test]
    fn columns_are_as_wide_as_their_widest_cell() {
        let rows = vec![
            vec![Cell::text("a"), Cell::Count(1200), Cell::Empty],
            vec![Cell::text("longer"), Cell::Count(7), Cell::text("x ")],
        ];
        let table = Table::new([left("id"), right("n"), left("note")], rows).with_total([
            Cell::text("total"),
            Cell::Count(1207),
            Cell::Empty,
        ]);
        let expected = "id         n  note\n\
                        a       1200  -\n\
                        longer     7  x\n\
                        total   1207  -\n";
        assert_eq!(table.to_text(), expected);
    }

    #[test]
    fn signs_follow_the_kind_of_cell() {
        let shown = |cell: Cell| cell.shown();
        assert_eq!(shown(Cell::Change(money("2.00"))), "+2.00");
        assert_eq!(shown(Cell::Change(-money("2.00"))), "-2.00");
        assert_eq!(shown(Cell::TakenOff(Money::ZERO)), "-0.00");
        assert_eq!(shown(Cell::Amount(-money("0.05"))), "-0.05");
    }
}
