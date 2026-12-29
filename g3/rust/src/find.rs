//! `find`: the invoices of a month that a filter picks.

use crate::filter::{AmountField, Filter, TextField, TextOperator};
use crate::invoice::Invoice;
use crate::money::Money;
use crate::table::{Cell, Table, left, right};

/// Whether a filter is true for an invoice.
fn matches(filter: &Filter, invoice: &Invoice) -> bool {
    match filter {
        Filter::Any(filters) => filters.iter().any(|filter| matches(filter, invoice)),
        Filter::All(filters) => filters.iter().all(|filter| matches(filter, invoice)),
        Filter::Not(filter) => !matches(filter, invoice),
        Filter::Text {
            field,
            operator,
            value,
        } => {
            let texts = texts(*field, invoice);
            match operator {
                TextOperator::Equal => texts.contains(&value.as_str()),
                TextOperator::NotEqual => !texts.contains(&value.as_str()),
                TextOperator::Contains => texts.iter().any(|text| text.contains(value)),
            }
        }
        Filter::Exempt(exempt) => invoice.account.exempt == *exempt,
        Filter::Lines { comparison, value } => {
            comparison.holds(&(invoice.lines.len() as i64), value)
        }
        Filter::Amount {
            field,
            comparison,
            value,
        } => comparison.holds(&amount(*field, invoice), value),
    }
}

/// What a field of text is for an invoice. Only `plan` can be other than one text.
fn texts<'a>(field: TextField, invoice: &Invoice<'a>) -> Vec<&'a str> {
    let account = invoice.account;
    match field {
        TextField::Account => vec![account.id.as_str()],
        TextField::Name => vec![&account.name],
        TextField::Region => vec![account.region.as_str()],
        TextField::Plan => {
            let plans = invoice.lines.iter().filter_map(|line| line.kind.plan());
            plans.map(|plan| plan.id.as_str()).collect()
        }
    }
}

fn amount(field: AmountField, invoice: &Invoice) -> Money {
    match field {
        AmountField::Subtotal => invoice.subtotal(),
        AmountField::Discount => invoice.discount(),
        AmountField::Tax => invoice.tax_amount(),
        AmountField::Total => invoice.total(),
        AmountField::Credit => invoice.credit,
        AmountField::Due => invoice.due(),
    }
}

/// The table of the invoices that the filter is true for.
pub fn find(filter: &Filter, invoices: &[Invoice]) -> Table {
    let found: Vec<&Invoice> = invoices
        .iter()
        .filter(|invoice| matches(filter, invoice))
        .collect();
    let rows = found.iter().map(|invoice| {
        vec![
            Cell::text(invoice.number),
            Cell::text(&invoice.account.id),
            Cell::text(&invoice.account.region),
            Cell::len(invoice.lines.len()),
            Cell::Amount(invoice.subtotal()),
            Cell::Amount(invoice.total()),
            Cell::Amount(invoice.due()),
        ]
    });
    let columns = [
        left("number"),
        left("account"),
        left("region"),
        right("lines"),
        right("subtotal"),
        right("total"),
        right("due"),
    ];
    Table::new(columns, rows.collect()).with_total([
        Cell::text("total"),
        Cell::Empty,
        Cell::Empty,
        Cell::len(found.iter().map(|invoice| invoice.lines.len()).sum()),
        Cell::Amount(found.iter().map(|invoice| invoice.subtotal()).sum()),
        Cell::Amount(found.iter().map(|invoice| invoice.total()).sum()),
        Cell::Amount(found.iter().map(|invoice| invoice.due()).sum()),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ledger::Ledger;
    use crate::testing::{self, period};

    /// The accounts whose invoice a filter picks, in one string.
    fn found(filter: &str) -> String {
        let input = testing::input(
            "plan id=pro name=P fee=10.00\n\
             plan id=pro-2 name=P fee=20.00\n\
             tax region=ON name=HST rate=10\n",
            "account id=a name=\"Anna and co\" region=ON\n\
             account id=b name=Bob region=QC exempt=yes\n\
             account id=c name=Cy region=QC\n\
             subscribe account=a on=2026-01-01 plan=pro\n\
             change account=a on=2026-01-11 plan=pro-2\n\
             subscribe account=b on=2026-01-01 plan=pro-2\n\
             extra account=c on=2026-01-01 amount=5.00 text=x\n\
             credit account=c on=2026-01-01 amount=1.00\n",
            "",
        );
        let ledger = Ledger::replay(&input, period("2026-01"));
        let table = find(
            &Filter::parse(filter).unwrap(),
            ledger.month(period("2026-01")),
        );
        let ids = table.rows.iter().map(|row| match &row[1] {
            Cell::Text(id) => id.clone(),
            cell => panic!("{cell:?} is no account"),
        });
        ids.collect()
    }

    #[test]
    fn text_is_compared_whole_or_in_part() {
        assert_eq!(found("account = a"), "a");
        assert_eq!(found("name ~ \"and\""), "a");
        assert_eq!(found("region != ON"), "bc");
    }

    #[test]
    fn a_plan_is_any_of_the_plans_of_the_invoice() {
        assert_eq!(found("plan = pro"), "a");
        assert_eq!(found("plan ~ pro"), "ab");
        assert_eq!(found("plan != pro"), "bc");
        assert_eq!(found("plan = pro and plan = pro-2"), "a");
    }

    #[test]
    fn numbers_and_flags() {
        assert_eq!(found("exempt = yes"), "b");
        assert_eq!(found("lines >= 2"), "a");
        assert_eq!(found("due < 5"), "c");
        assert_eq!(found("total = 5 or tax > 0"), "ac");
        assert_eq!(found("not (credit = 1 or discount = 0)"), "");
    }
}
