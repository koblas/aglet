//! `compare`: how an account's month differs from the month before.

use std::collections::BTreeMap;
use std::fmt;

use crate::invoice::Invoice;
use crate::line::LineKind;
use crate::money::Money;
use crate::table::{Cell, Table, left, right};

/// The rows, declared in the order they are printed in.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Row {
    Fee {
        plan: String,
    },
    /// The plan and the meter as one text, since the rows go by that.
    Usage {
        plan_and_meter: String,
    },
    Minimum {
        plan: String,
    },
    Extra,
    Discounts,
    Tax,
    Credit,
    Due,
}

#[derive(Clone, Copy, Debug, Default)]
struct Amounts {
    before: Money,
    after: Money,
}

impl fmt::Display for Row {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Fee { plan } => write!(f, "fee {plan}"),
            Self::Usage { plan_and_meter } => write!(f, "usage {plan_and_meter}"),
            Self::Minimum { plan } => write!(f, "minimum {plan}"),
            Self::Extra => f.write_str("extra"),
            Self::Discounts => f.write_str("discounts"),
            Self::Tax => f.write_str("tax"),
            Self::Credit => f.write_str("credit"),
            Self::Due => f.write_str("due"),
        }
    }
}

/// The table of two invoices of an account. A month without one counts as all zero.
pub fn compare(before: Option<&Invoice>, after: Option<&Invoice>) -> Table {
    let mut rows: BTreeMap<Row, Amounts> = BTreeMap::new();
    for (row, amount) in before.into_iter().flat_map(amounts) {
        rows.entry(row).or_default().before += amount;
    }
    for (row, amount) in after.into_iter().flat_map(amounts) {
        rows.entry(row).or_default().after += amount;
    }
    rows.retain(|row, amounts| {
        *row == Row::Due || !(amounts.before.is_zero() && amounts.after.is_zero())
    });
    let cells = rows.into_iter().map(|(row, Amounts { before, after })| {
        vec![
            Cell::text(row),
            Cell::Amount(before),
            Cell::Amount(after),
            Cell::Change(after - before),
        ]
    });
    Table::new(
        [
            left("line"),
            right("before"),
            right("after"),
            right("change"),
        ],
        cells.collect(),
    )
}

/// What an invoice adds to each row. A row can be there more than once.
fn amounts(invoice: &Invoice) -> Vec<(Row, Money)> {
    let lines = invoice.lines.iter().map(|line| {
        let row = match &line.kind {
            LineKind::Fee(part) => Row::Fee {
                plan: part.plan.id.to_string(),
            },
            LineKind::Usage(usage) => Row::Usage {
                plan_and_meter: format!("{}/{}", usage.part.plan.id, usage.meter.id),
            },
            LineKind::Minimum { part, .. } => Row::Minimum {
                plan: part.plan.id.to_string(),
            },
            LineKind::Extra { .. } => Row::Extra,
        };
        (row, line.amount)
    });
    let totals = [
        (Row::Discounts, -invoice.discount()),
        (Row::Tax, invoice.tax_amount()),
        (Row::Credit, -invoice.credit),
        (Row::Due, invoice.due()),
    ];
    lines.chain(totals).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ledger::Ledger;
    use crate::testing::{self, period};

    #[test]
    fn rows_of_both_months_are_put_together() {
        let input = testing::input(
            "meter id=m name=M unit=u\n\
             plan id=a name=A fee=31.00\n\
             plan id=a-b name=AB fee=0.00\n\
             charge plan=a meter=m model=flat rate=1\n\
             charge plan=a-b meter=m model=flat rate=1\n",
            "account id=x name=X region=ON\n\
             subscribe account=x on=2026-01-01 plan=a\n\
             change account=x on=2026-01-02 seats=2\n\
             change account=x on=2026-02-01 plan=a-b\n\
             credit account=x on=2026-02-01 amount=1.00\n",
            "use id=1 account=x meter=m on=2026-01-01 qty=2\n\
             use id=2 account=x meter=m on=2026-02-01 qty=5\n",
        );
        let ledger = Ledger::replay(&input, period("2026-02"));
        let invoice = |month: &str| ledger.month(period(month)).first();
        let expected = "line         before  after  change\n\
                        fee a         61.00   0.00  -61.00\n\
                        usage a-b/m    0.00   5.00   +5.00\n\
                        usage a/m      2.00   0.00   -2.00\n\
                        credit         0.00  -1.00   -1.00\n\
                        due           63.00   4.00  -59.00\n";
        assert_eq!(
            compare(invoice("2026-01"), invoice("2026-02")).to_text(),
            expected
        );
        let expected = "line       before  after  change\n\
                        fee a        0.00  61.00  +61.00\n\
                        usage a/m    0.00   2.00   +2.00\n\
                        due          0.00  63.00  +63.00\n";
        assert_eq!(compare(None, invoice("2026-01")).to_text(), expected);
    }
}
