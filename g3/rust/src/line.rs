//! The lines of an invoice, and their sums by kind.

use std::fmt;

use crate::calendar::Date;
use crate::catalog::{Meter, Plan};
use crate::money::Money;
use crate::pricing::Working;
use crate::rating::Rated;
use crate::timeline::Part;

#[derive(Clone, Debug)]
pub struct Line<'a> {
    pub amount: Money,
    pub kind: LineKind<'a>,
}

#[derive(Clone, Debug)]
pub enum LineKind<'a> {
    Fee(Part<'a>),
    Usage(UsageLine<'a>),
    /// Brings the usage lines of a part up to the least they cost.
    Minimum {
        part: Part<'a>,
        least: Money,
        usage: Money,
    },
    Extra {
        on: Date,
        text: &'a str,
    },
}

#[derive(Clone, Debug)]
pub struct UsageLine<'a> {
    pub part: Part<'a>,
    pub meter: &'a Meter,
    /// The units a full month has free.
    pub included: i64,
    pub rated: Rated<'a>,
    pub working: Working,
}

/// What some lines come to, by kind.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LineSums {
    pub fees: Money,
    /// Usage and minimum lines.
    pub usage: Money,
    pub extra: Money,
}

impl<'a> LineKind<'a> {
    /// The plan of the segment that the line comes from. An extra line has none.
    pub fn plan(&self) -> Option<&'a Plan> {
        match self {
            Self::Fee(part) | Self::Minimum { part, .. } => Some(part.plan),
            Self::Usage(usage) => Some(usage.part.plan),
            Self::Extra { .. } => None,
        }
    }
}

/// The text of the line on an invoice.
impl fmt::Display for LineKind<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Fee(part) => {
                let seats = Seats(part.seats);
                let (charged, month) = (part.charged_days(), part.days_in_month);
                write!(f, "{}, {seats}, {charged} of {month} days", part.plan.name)
            }
            Self::Usage(UsageLine { meter, rated, .. }) => {
                let (quantity, allowance) = (rated.quantity, rated.allowance);
                write!(
                    f,
                    "{}: {quantity} {}, {allowance} included",
                    meter.name, meter.unit
                )
            }
            Self::Minimum { part, .. } => write!(f, "{}: minimum usage", part.plan.name),
            Self::Extra { text, .. } => f.write_str(text),
        }
    }
}

/// A number of seats as text: `1 seat`, `2 seats`.
pub struct Seats(pub i64);

impl fmt::Display for Seats {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} {}",
            self.0,
            if self.0 == 1 { "seat" } else { "seats" }
        )
    }
}

impl LineSums {
    pub fn add(&mut self, line: &Line) {
        match line.kind {
            LineKind::Fee(_) => self.fees += line.amount,
            LineKind::Usage(_) | LineKind::Minimum { .. } => self.usage += line.amount,
            LineKind::Extra { .. } => self.extra += line.amount,
        }
    }

    pub fn of(lines: &[Line]) -> Self {
        let mut sums = Self::default();
        lines.iter().for_each(|line| sums.add(line));
        sums
    }

    pub fn total(&self) -> Money {
        self.fees + self.usage + self.extra
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::invoice::lines;
    use crate::testing::{self, money, period};

    #[test]
    fn lines_have_a_text_and_a_sum_by_kind() {
        let input = testing::input(
            "meter id=api name=\"API calls\" unit=call\n\
             plan id=p name=Pro fee=31.00 minimum=62.00\n\
             charge plan=p meter=api model=flat rate=0.01 included=31\n",
            "account id=a name=A region=ON\n\
             subscribe account=a on=2026-01-22 plan=p\n\
             extra account=a on=2026-01-01 amount=5.00 text=Setup\n",
            "use id=1 account=a meter=api on=2026-01-22 qty=110\n",
        );
        let lines = lines(&input, &input.accounts.by_id["a"], period("2026-01"));
        let texts: Vec<String> = lines
            .iter()
            .map(|line| format!("{} = {}", line.kind, line.amount))
            .collect();
        let expected = [
            "Pro, 1 seat, 10 of 31 days = 10.00",
            "API calls: 110 call, 10 included = 1.00",
            "Pro: minimum usage = 19.00",
            "Setup = 5.00",
        ];
        assert_eq!(texts, expected);
        let sums = LineSums::of(&lines);
        let expected = LineSums {
            fees: money("10.00"),
            usage: money("20.00"),
            extra: money("5.00"),
        };
        assert_eq!(sums, expected);
        assert_eq!(sums.total(), money("35.00"));
    }
}
