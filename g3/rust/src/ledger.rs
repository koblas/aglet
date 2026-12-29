//! The replay: every account's invoices, month by month, with the credit each one leaves.

use std::collections::BTreeMap;

use crate::account::{Account, EventKind};
use crate::calendar::{Date, Period};
use crate::fields::Id;
use crate::input::Input;
use crate::invoice::{self, Invoice, InvoiceNumber};
use crate::money::Money;

/// The invoices of all months up to one.
#[derive(Debug)]
pub struct Ledger<'a> {
    /// By the number of the invoice within a month.
    months: BTreeMap<Period, Vec<Invoice<'a>>>,
}

impl<'a> Ledger<'a> {
    /// Works out the invoices from the first event up to and including the month `through`.
    pub fn replay(input: &'a Input, through: Period) -> Self {
        let accounts = &input.accounts.by_id;
        let first_events = accounts
            .values()
            .filter_map(|account| account.events.first());
        let mut next = first_events.map(|event| event.on.period()).min();
        let mut credit_used: BTreeMap<&Id, Money> = BTreeMap::new();
        let mut months = BTreeMap::new();
        while let Some(period) = next.filter(|period| *period <= through) {
            let mut invoices = Vec::new();
            for account in accounts.values() {
                let lines = invoice::lines(input, account, period);
                if lines.is_empty() {
                    continue;
                }
                let used = credit_used.entry(&account.id).or_default();
                let balance = credit_given(account, period.last_day()) - *used;
                let number = InvoiceNumber {
                    period,
                    place: invoices.len() + 1,
                };
                let invoice = Invoice::new(input, account, number, lines, balance);
                *used += invoice.credit;
                invoices.push(invoice);
            }
            months.insert(period, invoices);
            next = Some(period.next());
        }
        Self { months }
    }

    /// The invoices of a month, by number.
    pub fn month(&self, period: Period) -> &[Invoice<'a>] {
        self.months.get(&period).map_or(&[], Vec::as_slice)
    }

    pub fn invoice(&self, period: Period, account: &Account) -> Option<&Invoice<'a>> {
        // A month goes by number, which is also the order of the account ids.
        let invoices = self.month(period);
        let found = invoices.binary_search_by(|invoice| invoice.account.id.cmp(&account.id));
        found.ok().map(|at| &invoices[at])
    }

    /// The invoices of an account, oldest first.
    pub fn invoices_of(&self, account: &Account) -> impl Iterator<Item = &Invoice<'a>> {
        self.months
            .keys()
            .filter_map(|period| self.invoice(*period, account))
    }
}

fn credit_given(account: &Account, day: Date) -> Money {
    let amounts = account
        .events_to(day)
        .iter()
        .filter_map(|event| match event.kind {
            EventKind::Credit { amount, .. } => Some(amount),
            _ => None,
        });
    amounts.sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{self, period};

    const CATALOG: &str = "plan id=p name=P fee=10.00\n";

    #[test]
    fn credit_is_used_up_month_by_month() {
        let input = testing::input(
            CATALOG,
            "account id=a name=A region=ON\n\
             subscribe account=a on=2026-01-01 plan=p\n\
             credit account=a on=2026-01-31 amount=12.00\n\
             credit account=a on=2026-04-01 amount=3.00\n",
            "",
        );
        let ledger = Ledger::replay(&input, period("2026-04"));
        let credits: Vec<String> = ledger
            .invoices_of(&input.accounts.by_id["a"])
            .map(|invoice| invoice.credit.to_string())
            .collect();
        assert_eq!(credits, ["10.00", "2.00", "0.00", "3.00"]);
    }

    #[test]
    fn numbers_count_only_accounts_with_an_invoice() {
        let input = testing::input(
            CATALOG,
            "account id=c name=C region=ON\n\
             account id=b name=B region=ON\n\
             account id=a name=A region=ON\n\
             subscribe account=c on=2026-01-01 plan=p\n\
             extra account=a on=2026-02-01 amount=1.00 text=x\n",
            "",
        );
        let ledger = Ledger::replay(&input, period("2026-02"));
        let numbers = |month: &str| -> Vec<String> {
            let invoices = ledger.month(period(month)).iter();
            invoices
                .map(|i| format!("{} {}", i.number, i.account.id))
                .collect()
        };
        assert_eq!(numbers("2026-01"), ["2026-01/0001 c"]);
        assert_eq!(numbers("2026-02"), ["2026-02/0001 a", "2026-02/0002 c"]);
        assert_eq!(numbers("2026-03"), [""; 0]);
        assert!(
            ledger
                .invoice(period("2026-01"), &input.accounts.by_id["a"])
                .is_none()
        );
    }
}
