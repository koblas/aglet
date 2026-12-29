//! `history`: an account's events and invoices, and what it owes after each.

use crate::account::{Account, Event, EventKind};
use crate::calendar::{Date, Period};
use crate::catalog::Catalog;
use crate::invoice::issue_day;
use crate::ledger::Ledger;
use crate::line::Seats;
use crate::money::Money;
use crate::table::{Cell, Table, left, right};
use crate::timeline::Subscription;

struct Entry {
    on: Date,
    name: &'static str,
    detail: Cell,
    amount: Cell,
    /// What it adds to the balance.
    owed: Money,
}

/// The table of an account from a ledger that ends at `period`.
pub fn history(account: &Account, catalog: &Catalog, ledger: &Ledger, period: Period) -> Table {
    let invoices = ledger.invoices_of(account).map(|invoice| Entry {
        on: invoice.issued(),
        name: "invoice",
        detail: Cell::text(invoice.number),
        amount: Cell::Amount(invoice.due()),
        owed: invoice.due(),
    });
    let mut entries: Vec<Entry> = invoices.collect();
    let mut subscription = None;
    for event in account.events_to(issue_day(period)) {
        let before = subscription;
        subscription = Subscription::after(before, event, catalog).unwrap_or(before);
        entries.push(entry(event, before, subscription));
    }
    // The sort is stable, so on one date the invoice stays before the events.
    entries.sort_by_key(|entry| entry.on);

    let mut balance = Money::ZERO;
    let rows = entries.into_iter().map(|entry| {
        balance += entry.owed;
        vec![
            Cell::text(entry.on),
            Cell::text(entry.name),
            entry.detail,
            entry.amount,
            Cell::Amount(balance),
        ]
    });
    let columns = [
        left("date"),
        left("event"),
        left("detail"),
        right("amount"),
        right("balance"),
    ];
    Table::new(columns, rows.collect())
}

/// The entry of an event, with the subscription `before` and `after` it.
fn entry(event: &Event, before: Option<Subscription>, after: Option<Subscription>) -> Entry {
    let plan_and_seats = after.map(|s| format!("{}, {}", s.plan.id, Seats(s.seats)));
    let (name, detail, amount, owed) = match &event.kind {
        EventKind::Subscribe { .. } => {
            let trial = after.map(|s| s.trial_end).filter(|end| *end > event.on);
            let trial = trial.map(|end| format!(", trial to {}", end.previous()));
            let detail = plan_and_seats.map(|text| text + &trial.unwrap_or_default());
            ("subscribe", detail, Cell::Empty, Money::ZERO)
        }
        EventKind::Change { .. } => ("change", plan_and_seats, Cell::Empty, Money::ZERO),
        EventKind::Cancel => (
            "cancel",
            before.map(|s| s.plan.id.to_string()),
            Cell::Empty,
            Money::ZERO,
        ),
        EventKind::Redeem { coupon } => {
            ("redeem", Some(coupon.to_string()), Cell::Empty, Money::ZERO)
        }
        EventKind::Credit { amount, note } => {
            ("credit", note.clone(), Cell::Amount(*amount), Money::ZERO)
        }
        EventKind::Extra { amount, text } => (
            "extra",
            Some(text.clone()),
            Cell::Amount(*amount),
            Money::ZERO,
        ),
        EventKind::Payment { amount } => ("payment", None, Cell::TakenOff(*amount), -*amount),
    };
    Entry {
        on: event.on,
        name,
        detail: detail.map_or(Cell::Empty, Cell::Text),
        amount,
        owed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{self, period};

    #[test]
    fn invoices_come_before_the_events_of_their_day() {
        let input = testing::input(
            "plan id=p name=P fee=10.00 trial=10\nplan id=q name=Q fee=28.00\n",
            "account id=a name=A region=ON\n\
             subscribe account=a on=2026-01-22 plan=p\n\
             change account=a on=2026-02-01 plan=q seats=2\n\
             payment account=a on=2026-03-01 amount=60.00\n\
             payment account=a on=2026-03-01 amount=0.00\n\
             credit account=a on=2026-03-01 amount=1.00\n\
             cancel account=a on=2026-03-01\n\
             payment account=a on=2026-03-02 amount=1.00\n",
            "",
        );
        let ledger = Ledger::replay(&input, period("2026-02"));
        let account = &input.accounts.by_id["a"];
        let table = history(account, &input.catalog, &ledger, period("2026-02"));
        let expected = "date        event      detail                          amount  balance\n\
             2026-01-22  subscribe  p, 1 seat, trial to 2026-01-31       -     0.00\n\
             2026-02-01  change     q, 2 seats                           -     0.00\n\
             2026-03-01  invoice    2026-02/0001                     56.00    56.00\n\
             2026-03-01  payment    -                               -60.00    -4.00\n\
             2026-03-01  payment    -                                -0.00    -4.00\n\
             2026-03-01  credit     -                                 1.00    -4.00\n\
             2026-03-01  cancel     q                                    -    -4.00\n";
        assert_eq!(table.to_text(), expected);
    }
}
