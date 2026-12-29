//! `remind`: a letter to each account that is late.

use crate::account::Account;
use crate::aging::{LateStage, OpenInvoice, Stage, Standing};
use crate::calendar::{Date, Period};
use crate::input::Input;
use crate::invoice::issue_day;
use crate::ledger::Ledger;
use crate::money::Money;
use crate::table::{Cell, Table, left, right};
use crate::wrap::wrap;

const WIDTH: usize = 60;
const DAYS_TO_PAY: i64 = 14;
const DAYS_TO_SUSPENSION: i64 = 7;

#[derive(Debug)]
pub struct Letter<'a> {
    account: &'a Account,
    date: Date,
    stage: LateStage,
    /// The days that the most late invoice is late.
    days_late: i64,
    /// The invoices that are late, oldest first.
    late: Vec<OpenInvoice<'a>>,
}

/// The letters at a period, by account, from a ledger that ends there.
pub fn letters<'a>(input: &'a Input, ledger: &'a Ledger<'a>, period: Period) -> Vec<Letter<'a>> {
    let letter = |account| {
        let standing = Standing::of(ledger, account, period);
        let Stage::Late(stage) = standing.stage() else {
            return None;
        };
        let days_late = standing.most_days_late();
        let late = standing
            .open
            .into_iter()
            .filter(|open| open.days_late > 0)
            .collect();
        Some(Letter {
            account,
            date: issue_day(period),
            stage,
            days_late,
            late,
        })
    };
    input.accounts.by_id.values().filter_map(letter).collect()
}

impl Letter<'_> {
    pub fn to_text(&self) -> String {
        let Account { id, name, .. } = self.account;
        let paragraph = wrap(&self.paragraph(), WIDTH).join("\n");
        let table = self.table().to_text();
        format!(
            "To: {id} ({name})\nDate: {}\n\n{paragraph}\n\n{table}",
            self.date
        )
    }

    fn sum(&self) -> Money {
        self.late.iter().map(|late| late.open).sum()
    }

    fn paragraph(&self) -> String {
        let (name, late, days) = (&self.account.name, self.sum(), self.days_late);
        match self.stage {
            LateStage::Reminder => format!(
                "Dear {name}, {late} of your account is past the day it was payable. If you have \
                 paid in the last few days, please ignore this letter."
            ),
            LateStage::Warning => format!(
                "Dear {name}, {late} of your account is up to {days} days late. Please pay it by \
                 {} to keep your plan running.",
                self.date.plus_days(DAYS_TO_PAY)
            ),
            LateStage::Suspend => format!(
                "Dear {name}, {late} of your account is up to {days} days late. Your plan will be \
                 suspended on {} unless the full amount reaches us before that day.",
                self.date.plus_days(DAYS_TO_SUSPENSION)
            ),
        }
    }

    fn table(&self) -> Table {
        let rows = self.late.iter().map(|late| {
            vec![
                Cell::text(late.invoice.number),
                Cell::text(late.invoice.payable()),
                Cell::Count(late.days_late),
                Cell::Amount(late.open),
            ]
        });
        let columns = [
            left("invoice"),
            left("payable"),
            right("days late"),
            right("open"),
        ];
        let total = [
            Cell::text("total"),
            Cell::Empty,
            Cell::Empty,
            Cell::Amount(self.sum()),
        ];
        Table::new(columns, rows.collect()).with_total(total)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{self, period};

    fn texts(month: &str) -> Vec<String> {
        let input = testing::input(
            "plan id=p name=P fee=10.00\n",
            "account id=a name=\"Ann  Lee\" region=ON terms=30\n\
             account id=b name=B region=ON terms=365\n\
             subscribe account=a on=2026-01-01 plan=p\n\
             subscribe account=b on=2026-01-01 plan=p\n",
            "",
        );
        let ledger = Ledger::replay(&input, period(month));
        letters(&input, &ledger, period(month))
            .iter()
            .map(Letter::to_text)
            .collect()
    }

    #[test]
    fn a_letter_lists_only_what_is_late() {
        assert!(texts("2026-02").is_empty());
        let expected = "To: a (Ann  Lee)\n\
                        Date: 2026-04-01\n\
                        \n\
                        Dear Ann Lee, 20.00 of your account is up to 29 days late.\n\
                        Please pay it by 2026-04-15 to keep your plan running.\n\
                        \n\
                        invoice       payable     days late   open\n\
                        2026-01/0001  2026-03-03         29  10.00\n\
                        2026-02/0001  2026-03-31          1  10.00\n\
                        total         -                   -  20.00\n";
        assert_eq!(texts("2026-03"), [expected]);
    }

    #[test]
    fn an_account_is_suspended_a_week_after_the_letter() {
        let letters = texts("2026-04");
        assert!(letters[0].contains("up to 59 days late"));
        assert!(
            letters[0]
                .replace('\n', " ")
                .contains("suspended on 2026-05-08 unless")
        );
    }
}
