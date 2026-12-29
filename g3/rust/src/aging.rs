//! How an account stands: which invoices its payments leave open, and how late they are.

use std::fmt;

use crate::account::{Account, EventKind};
use crate::calendar::{Date, Period};
use crate::invoice::{Invoice, issue_day};
use crate::ledger::Ledger;
use crate::money::Money;

/// How late an open amount is, in the steps of the `aging` report.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bucket {
    Current,
    To30,
    To60,
    To90,
    Over90,
}

/// What is done about an account by its most late invoice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Ok,
    Late(LateStage),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LateStage {
    Reminder,
    Warning,
    Suspend,
}

/// An invoice that is not paid in full.
#[derive(Clone, Copy, Debug)]
pub struct OpenInvoice<'a> {
    pub invoice: &'a Invoice<'a>,
    pub open: Money,
    /// Days from the day it is payable; zero or less when it is not late.
    pub days_late: i64,
}

/// An account on the day the invoices of a month are issued.
#[derive(Clone, Debug)]
pub struct Standing<'a> {
    /// Oldest first.
    pub open: Vec<OpenInvoice<'a>>,
    /// What is left of the payments when all invoices are paid.
    pub prepaid: Money,
}

impl Bucket {
    fn of(days_late: i64) -> Self {
        match days_late {
            ..=0 => Self::Current,
            1..=30 => Self::To30,
            31..=60 => Self::To60,
            61..=90 => Self::To90,
            _ => Self::Over90,
        }
    }
}

impl Stage {
    fn of(days_late: i64) -> Self {
        match days_late {
            ..=0 => Self::Ok,
            1..=14 => Self::Late(LateStage::Reminder),
            15..=45 => Self::Late(LateStage::Warning),
            _ => Self::Late(LateStage::Suspend),
        }
    }
}

impl fmt::Display for Stage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Ok => "ok",
            Self::Late(LateStage::Reminder) => "reminder",
            Self::Late(LateStage::Warning) => "warning",
            Self::Late(LateStage::Suspend) => "suspend",
        })
    }
}

impl<'a> Standing<'a> {
    /// Pays the invoices of a ledger that ends at `period`, oldest first, with the payments up to
    /// the day that month's invoices are issued.
    pub fn of(ledger: &'a Ledger<'a>, account: &Account, period: Period) -> Self {
        let day = issue_day(period);
        let mut paid = payments_to(account, day);
        let mut open = Vec::new();
        for invoice in ledger.invoices_of(account) {
            let covered = paid.min(invoice.due());
            paid -= covered;
            let left = invoice.due() - covered;
            if !left.is_zero() {
                let days_late = day.days_since(invoice.payable());
                open.push(OpenInvoice {
                    invoice,
                    open: left,
                    days_late,
                });
            }
        }
        Self {
            open,
            prepaid: paid,
        }
    }

    pub fn open_in(&self, bucket: Bucket) -> Money {
        let in_bucket = self
            .open
            .iter()
            .filter(|open| Bucket::of(open.days_late) == bucket);
        in_bucket.map(|open| open.open).sum()
    }

    /// The days that the most late open invoice is late; zero or less when none is.
    pub fn most_days_late(&self) -> i64 {
        self.open
            .iter()
            .map(|open| open.days_late)
            .max()
            .unwrap_or(0)
    }

    pub fn stage(&self) -> Stage {
        Stage::of(self.most_days_late())
    }
}

fn payments_to(account: &Account, day: Date) -> Money {
    let amounts = account
        .events_to(day)
        .iter()
        .filter_map(|event| match event.kind {
            EventKind::Payment { amount } => Some(amount),
            _ => None,
        });
    amounts.sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{self, money, period};

    #[test]
    fn buckets_and_stages_end_where_the_table_says() {
        let buckets = [
            (-5, Bucket::Current),
            (0, Bucket::Current),
            (1, Bucket::To30),
            (30, Bucket::To30),
            (31, Bucket::To60),
            (60, Bucket::To60),
            (61, Bucket::To90),
            (90, Bucket::To90),
            (91, Bucket::Over90),
        ];
        for (days, bucket) in buckets {
            assert_eq!(Bucket::of(days), bucket, "{days}");
        }
        let stages = [
            (0, "ok"),
            (1, "reminder"),
            (14, "reminder"),
            (15, "warning"),
            (45, "warning"),
            (46, "suspend"),
        ];
        for (days, stage) in stages {
            assert_eq!(Stage::of(days).to_string(), stage, "{days}");
        }
    }

    #[test]
    fn payments_pay_the_oldest_invoice_first() {
        let accounts = "account id=a name=A region=ON terms=10\n\
                        subscribe account=a on=2026-01-01 plan=p\n\
                        payment account=a on=2026-01-01 amount=4.00\n\
                        payment account=a on=2026-03-01 amount=8.00\n\
                        payment account=a on=2026-03-02 amount=50.00\n";
        let input = testing::input("plan id=p name=P fee=10.00\n", accounts, "");
        let account = &input.accounts.by_id["a"];

        // The payment on the day of the standing counts, the one after it does not.
        let ledger = Ledger::replay(&input, period("2026-02"));
        let standing = Standing::of(&ledger, account, period("2026-02"));
        let open: Vec<_> = standing
            .open
            .iter()
            .map(|o| (o.invoice.number.to_string(), o.open))
            .collect();
        assert_eq!(open, [("2026-02/0001".to_owned(), money("8.00"))]);
        assert_eq!(standing.most_days_late(), -10);
        assert_eq!(standing.stage(), Stage::Ok);
        assert_eq!(standing.prepaid, Money::ZERO);

        let ledger = Ledger::replay(&input, period("2026-03"));
        let standing = Standing::of(&ledger, account, period("2026-03"));
        assert!(standing.open.is_empty());
        assert_eq!(standing.prepaid, money("32.00"));
    }
}
