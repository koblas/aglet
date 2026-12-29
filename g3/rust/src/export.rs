//! Tables as CSV and JSON. Neither has the total row.

use crate::table::{Cell, Table};

pub fn to_csv(table: &Table) -> String {
    let header = table
        .columns
        .iter()
        .map(|column| column.name.to_owned())
        .collect();
    let rows = table
        .rows
        .iter()
        .map(|row| row.iter().map(csv_cell).collect());
    let lines = std::iter::once(header).chain(rows);
    lines
        .map(|cells: Vec<String>| cells.join(",") + "\n")
        .collect()
}

pub fn to_json(table: &Table) -> String {
    if table.rows.is_empty() {
        return "[]\n".to_owned();
    }
    let object = |row: &Vec<Cell>| {
        let pairs = table.columns.iter().zip(row);
        let members =
            pairs.map(|(column, cell)| format!("\"{}\": {}", column.name, json_cell(cell)));
        format!("  {{{}}}", members.collect::<Vec<_>>().join(", "))
    };
    let objects: Vec<String> = table.rows.iter().map(object).collect();
    format!("[\n{}\n]\n", objects.join(",\n"))
}

/// The number that a cell holds, as both formats write it.
fn number(cell: &Cell) -> Option<String> {
    match cell {
        Cell::Empty | Cell::Text(_) => None,
        Cell::Count(count) => Some(count.to_string()),
        Cell::Amount(amount) | Cell::Change(amount) => Some(amount.to_string()),
        Cell::TakenOff(amount) => Some(format!("-{amount}")),
    }
}

fn csv_cell(cell: &Cell) -> String {
    match cell {
        Cell::Text(text) if text.contains([',', '"']) => {
            format!("\"{}\"", text.replace('"', "\"\""))
        }
        Cell::Text(text) => text.clone(),
        _ => number(cell).unwrap_or_default(),
    }
}

fn json_cell(cell: &Cell) -> String {
    match cell {
        Cell::Text(text) => {
            format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
        }
        _ => number(cell).unwrap_or_else(|| "null".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::money::Money;
    use crate::table::{left, right};
    use crate::testing::money;

    fn table() -> Table {
        let rows = vec![
            vec![Cell::text(r#"a "b", \c"#), Cell::Change(money("1.00"))],
            vec![Cell::Empty, Cell::TakenOff(Money::ZERO)],
        ];
        Table::new([left("text"), right("amount")], rows)
            .with_total([Cell::text("total"), Cell::Empty])
    }

    #[test]
    fn csv_quotes_only_where_it_must() {
        let expected = "text,amount\n\"a \"\"b\"\", \\c\",1.00\n,-0.00\n";
        assert_eq!(to_csv(&table()), expected);
    }

    #[test]
    fn json_has_numbers_nulls_and_escapes() {
        let expected = "[\n  {\"text\": \"a \\\"b\\\", \\\\c\", \"amount\": 1.00},\n  \
                        {\"text\": null, \"amount\": -0.00}\n]\n";
        assert_eq!(to_json(&table()), expected);
        assert_eq!(to_json(&Table::new([left("text")], Vec::new())), "[]\n");
    }
}
