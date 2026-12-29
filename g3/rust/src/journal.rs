//! An invoice as postings to the books.

use std::fmt;

use crate::fields::Region;
use crate::invoice::Invoice;
use crate::money::Money;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Debit,
    Credit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Book<'a> {
    Receivable,
    AccountCredit,
    Discounts,
    RevenueFees,
    RevenueUsage,
    RevenueExtra,
    Tax(&'a Region),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Posting<'a> {
    pub side: Side,
    pub book: Book<'a>,
    /// Above zero.
    pub amount: Money,
}

impl fmt::Display for Side {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Debit => "debit",
            Self::Credit => "credit",
        })
    }
}

impl fmt::Display for Book<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Receivable => f.write_str("receivable"),
            Self::AccountCredit => f.write_str("account-credit"),
            Self::Discounts => f.write_str("discounts"),
            Self::RevenueFees => f.write_str("revenue-fees"),
            Self::RevenueUsage => f.write_str("revenue-usage"),
            Self::RevenueExtra => f.write_str("revenue-extra"),
            Self::Tax(region) => write!(f, "tax-{region}"),
        }
    }
}

impl fmt::Display for Posting<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {} {}", self.side, self.book, self.amount)
    }
}

/// The postings of an invoice, without those of zero.
///
/// # Panics
///
/// When debits and credits differ, which only a defect in the invoice can cause.
pub fn postings<'a>(invoice: &Invoice<'a>) -> Vec<Posting<'a>> {
    let sums = invoice.sums;
    let mut postings = vec![
        Posting {
            side: Side::Debit,
            book: Book::Receivable,
            amount: invoice.due(),
        },
        Posting {
            side: Side::Debit,
            book: Book::AccountCredit,
            amount: invoice.credit,
        },
        Posting {
            side: Side::Debit,
            book: Book::Discounts,
            amount: invoice.discount(),
        },
        Posting {
            side: Side::Credit,
            book: Book::RevenueFees,
            amount: sums.fees,
        },
        Posting {
            side: Side::Credit,
            book: Book::RevenueUsage,
            amount: sums.usage,
        },
        Posting {
            side: Side::Credit,
            book: Book::RevenueExtra,
            amount: sums.extra,
        },
    ];
    postings.extend(invoice.tax.map(|due| Posting {
        side: Side::Credit,
        book: Book::Tax(&due.tax.region),
        amount: due.amount,
    }));
    postings.retain(|posting| !posting.amount.is_zero());
    let sum = |side| -> Money {
        postings
            .iter()
            .filter(|posting| posting.side == side)
            .map(|posting| posting.amount)
            .sum()
    };
    let (debits, credits) = (sum(Side::Debit), sum(Side::Credit));
    assert_eq!(
        debits, credits,
        "the postings of invoice {} balance",
        invoice.number
    );
    postings
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ledger::Ledger;
    use crate::testing::{self, period};

    #[test]
    fn postings_of_zero_are_left_out() {
        let input = testing::input(
            "plan id=p name=P fee=10.00\n\
             coupon id=c kind=amount value=2.00 months=1\n\
             tax region=ON name=HST rate=10\n",
            "account id=a name=A region=ON\n\
             subscribe account=a on=2026-01-01 plan=p\n\
             redeem account=a on=2026-01-01 coupon=c\n\
             extra account=a on=2026-01-01 amount=1.00 text=x\n\
             credit account=a on=2026-01-01 amount=20.90\n",
            "",
        );
        let ledger = Ledger::replay(&input, period("2026-02"));
        let shown = |month: &str| -> Vec<String> {
            postings(&ledger.month(period(month))[0])
                .iter()
                .map(ToString::to_string)
                .collect()
        };
        let expected = [
            "debit account-credit 9.90",
            "debit discounts 2.00",
            "credit revenue-fees 10.00",
            "credit revenue-extra 1.00",
            "credit tax-ON 0.90",
        ];
        assert_eq!(shown("2026-01"), expected);
        assert_eq!(
            shown("2026-02"),
            [
                "debit account-credit 11.00",
                "credit revenue-fees 10.00",
                "credit tax-ON 1.00"
            ]
        );
    }
}
