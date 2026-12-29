//! One account's invoice for one month.

use std::fmt;

use crate::account::{Account, EventKind};
use crate::calendar::{Date, Period};
use crate::catalog::Charge;
use crate::discount::{Discount, discounts};
use crate::input::Input;
use crate::line::{Line, LineKind, LineSums, UsageLine};
use crate::money::Money;
use crate::pricing;
use crate::rating;
use crate::tax::{TaxDue, tax_due};
use crate::timeline::{self, Part};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InvoiceNumber {
    pub period: Period,
    /// The account's place, from 1, among those with an invoice for the month.
    pub place: usize,
}

#[derive(Clone, Debug)]
pub struct Invoice<'a> {
    pub number: InvoiceNumber,
    pub account: &'a Account,
    /// At least one.
    pub lines: Vec<Line<'a>>,
    pub sums: LineSums,
    pub discounts: Vec<Discount<'a>>,
    pub tax: Option<TaxDue<'a>>,
    /// How much of the account's credit it uses.
    pub credit: Money,
}

impl fmt::Display for InvoiceNumber {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{:04}", self.period, self.place)
    }
}

impl<'a> Invoice<'a> {
    /// Makes an invoice of the lines of a month. `balance` is the credit the account has left.
    pub fn new(
        input: &'a Input,
        account: &'a Account,
        number: InvoiceNumber,
        lines: Vec<Line<'a>>,
        balance: Money,
    ) -> Self {
        let sums = LineSums::of(&lines);
        let discounts = discounts(account, &input.catalog, number.period, &sums);
        let mut invoice = Self {
            number,
            account,
            lines,
            sums,
            discounts,
            tax: None,
            credit: Money::ZERO,
        };
        invoice.tax = tax_due(account, &input.catalog, invoice.taxable());
        invoice.credit = balance.min(invoice.total());
        invoice
    }

    pub fn period(&self) -> Period {
        self.number.period
    }

    pub fn subtotal(&self) -> Money {
        self.sums.total()
    }

    pub fn discount(&self) -> Money {
        self.discounts.iter().map(|discount| discount.amount).sum()
    }

    pub fn taxable(&self) -> Money {
        self.subtotal() - self.discount()
    }

    /// The amount of the tax, zero when there is none.
    pub fn tax_amount(&self) -> Money {
        self.tax.map_or(Money::ZERO, |tax| tax.amount)
    }

    pub fn total(&self) -> Money {
        self.taxable() + self.tax_amount()
    }

    pub fn due(&self) -> Money {
        self.total() - self.credit
    }

    pub fn issued(&self) -> Date {
        issue_day(self.period())
    }

    pub fn payable(&self) -> Date {
        self.issued().plus_days(self.account.terms)
    }
}

/// The day the invoices of a month are issued: the first of the next.
pub fn issue_day(period: Period) -> Date {
    period.next().first_day()
}

/// The lines that a month gives an account.
pub fn lines<'a>(input: &'a Input, account: &'a Account, period: Period) -> Vec<Line<'a>> {
    let segments = timeline::segments(account, &input.catalog);
    let parts = segments
        .iter()
        .filter_map(|segment| segment.part_in(period));
    let mut lines: Vec<Line> = parts
        .flat_map(|part| part_lines(input, account, part))
        .collect();
    lines.extend(account.events.iter().filter_map(|event| match &event.kind {
        EventKind::Extra { amount, text } if event.on.period() == period => Some(Line {
            amount: *amount,
            kind: LineKind::Extra { on: event.on, text },
        }),
        _ => None,
    }));
    lines
}

fn part_lines<'a>(input: &'a Input, account: &Account, part: Part<'a>) -> Vec<Line<'a>> {
    let charged_days = part.charged_days();
    let mut lines = Vec::new();
    if charged_days > 0 {
        let full = part.plan.fee * part.seats;
        let amount = full.prorated(charged_days, part.days_in_month);
        lines.push(Line {
            amount,
            kind: LineKind::Fee(part),
        });
    }
    let usage_lines = usage_lines(input, account, part);
    let usage = usage_lines.iter().map(|line| line.amount).sum();
    lines.extend(usage_lines);
    let least = part.plan.minimum.prorated(charged_days, part.days_in_month);
    if usage < least {
        let kind = LineKind::Minimum { part, least, usage };
        lines.push(Line {
            amount: least - usage,
            kind,
        });
    }
    lines
}

fn usage_lines<'a>(input: &'a Input, account: &Account, part: Part<'a>) -> Vec<Line<'a>> {
    let line = |charge: &'a Charge| {
        let meter = &input.catalog.meters[&charge.meter];
        let records = input
            .usage
            .between(&account.id, &meter.id, part.charged_from, part.end);
        let rated = rating::rate(&part, charge, meter, records)?;
        let price = pricing::price(&charge.model, rated.billable);
        let included = charge.included;
        let kind = LineKind::Usage(UsageLine {
            part,
            meter,
            included,
            rated,
            working: price.working,
        });
        Some(Line {
            amount: price.amount,
            kind,
        })
    };
    input
        .catalog
        .charges_of(part.plan)
        .filter_map(line)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{self, date, money, period};

    const CATALOG: &str = "meter id=api name=API unit=call\n\
                           plan id=p name=P fee=10.00 trial=31 minimum=5.00\n\
                           plan id=q name=Q fee=0.00\n\
                           charge plan=p meter=api model=flat rate=1\n\
                           coupon id=c kind=percent value=10\n\
                           tax region=ON name=HST rate=13\n";

    fn invoice(input: &Input, month: &str, balance: &str) -> (String, Date) {
        let account = &input.accounts.by_id["a"];
        let number = InvoiceNumber {
            period: period(month),
            place: 12,
        };
        let lines = lines(input, account, period(month));
        let invoice = Invoice::new(input, account, number, lines, money(balance));
        let amounts = [
            invoice.subtotal(),
            invoice.discount(),
            invoice.tax_amount(),
            invoice.total(),
            invoice.credit,
            invoice.due(),
        ];
        let amounts = amounts.map(|amount| amount.to_string()).join(" ");
        (format!("{} {amounts}", invoice.number), invoice.payable())
    }

    #[test]
    fn totals_follow_from_the_lines() {
        let input = testing::input(
            CATALOG,
            "account id=a name=A region=ON terms=15\n\
             subscribe account=a on=2026-01-01 plan=p seats=2\n\
             redeem account=a on=2026-02-01 coupon=c\n",
            "",
        );
        let expected = "2026-02/0012 25.00 2.50 2.93 25.43 1.00 24.43";
        assert_eq!(
            invoice(&input, "2026-02", "1.00"),
            (expected.to_owned(), date("2026-03-16"))
        );
        let expected = "2026-02/0012 25.00 2.50 2.93 25.43 25.43 0.00";
        assert_eq!(invoice(&input, "2026-02", "99.00").0, expected);
    }

    #[test]
    fn a_trial_month_has_no_lines_and_a_free_plan_has_one() {
        let input = testing::input(
            CATALOG,
            "account id=a name=A region=ON\n\
             subscribe account=a on=2026-01-01 plan=p\n\
             cancel account=a on=2026-02-01\n\
             subscribe account=a on=2026-02-01 plan=q\n",
            "use id=1 account=a meter=api on=2026-01-31 qty=5\n",
        );
        let account = &input.accounts.by_id["a"];
        assert!(lines(&input, account, period("2026-01")).is_empty());
        let free = lines(&input, account, period("2026-02"));
        assert_eq!(free.len(), 1);
        assert_eq!(free[0].amount, Money::ZERO);
    }
}
