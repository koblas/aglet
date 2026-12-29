//! Amounts, rates and percentages, all as whole numbers of their smallest unit.

use std::fmt;
use std::iter::Sum;
use std::ops::{Add, AddAssign, Mul, Neg, Sub, SubAssign};

use crate::digits;

/// An amount in cents.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Money(i64);

/// The price of one unit, in millionths of the currency unit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rate(i64);

/// A percentage, in hundredths of a percent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Percent(i64);

/// Units times their rates, not yet rounded to cents.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cost(i64);

/// `n / d` to the nearest whole number, halves up. `n` is not negative.
fn round_div(n: i64, d: i64) -> i64 {
    n / d + i64::from(2 * (n % d) >= d)
}

impl Money {
    pub const ZERO: Self = Self(0);

    pub const fn from_cents(cents: i64) -> Self {
        Self(cents)
    }

    /// Reads an amount with its two decimals, such as `49.00`.
    pub fn parse(text: &str) -> Option<Self> {
        let (units, cents) = text.split_once('.')?;
        if cents.len() != 2 {
            return None;
        }
        Some(Self(
            digits::whole(units, 7)? * 100 + digits::whole(cents, 2)?,
        ))
    }

    /// The share that `part` days of `whole` have in the amount, rounded.
    pub fn prorated(self, part: i64, whole: i64) -> Self {
        Self(round_div(self.0 * part, whole))
    }

    pub fn is_zero(self) -> bool {
        self.0 == 0
    }

    /// The amount with a `+` in front when it is above zero.
    pub fn signed(self) -> String {
        if self.0 > 0 {
            format!("+{self}")
        } else {
            self.to_string()
        }
    }
}

impl fmt::Display for Money {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sign = if self.0 < 0 { "-" } else { "" };
        let cents = self.0.abs();
        write!(f, "{sign}{}.{:02}", cents / 100, cents % 100)
    }
}

impl Add for Money {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        Self(self.0 + other.0)
    }
}

impl AddAssign for Money {
    fn add_assign(&mut self, other: Self) {
        *self = *self + other;
    }
}

impl Sub for Money {
    type Output = Self;

    fn sub(self, other: Self) -> Self {
        Self(self.0 - other.0)
    }
}

impl SubAssign for Money {
    fn sub_assign(&mut self, other: Self) {
        *self = *self - other;
    }
}

impl Neg for Money {
    type Output = Self;

    fn neg(self) -> Self {
        Self(-self.0)
    }
}

impl Mul<i64> for Money {
    type Output = Self;

    fn mul(self, count: i64) -> Self {
        Self(self.0 * count)
    }
}

impl Sum for Money {
    fn sum<I: Iterator<Item = Self>>(amounts: I) -> Self {
        amounts.fold(Self::ZERO, Add::add)
    }
}

impl Rate {
    /// Reads a rate with up to six decimals, such as `0.0025`.
    pub fn parse(text: &str) -> Option<Self> {
        digits::decimal(text, 3, 6).map(Self)
    }

    pub fn cost_of(self, units: i64) -> Cost {
        Cost(self.0 * units)
    }
}

impl fmt::Display for Rate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = format!("{}.{:06}", self.0 / 1_000_000, self.0 % 1_000_000);
        f.write_str(text.trim_end_matches('0').trim_end_matches('.'))
    }
}

impl Cost {
    pub fn rounded(self) -> Money {
        Money(round_div(self.0, 10_000))
    }
}

impl Sum for Cost {
    fn sum<I: Iterator<Item = Self>>(costs: I) -> Self {
        Self(costs.map(|cost| cost.0).sum())
    }
}

impl Percent {
    /// Reads a percentage of at most 100, with up to two decimals.
    pub fn parse(text: &str) -> Option<Self> {
        digits::decimal(text, 3, 2)
            .filter(|&hundredths| hundredths <= 10_000)
            .map(Self)
    }

    /// This percentage of `base`, rounded.
    pub fn of(self, base: Money) -> Money {
        Money(round_div(base.0 * self.0, 10_000))
    }
}

impl fmt::Display for Percent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{:02}%", self.0 / 100, self.0 % 100)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn halves_round_up() {
        assert_eq!(round_div(4, 10), 0);
        assert_eq!(round_div(5, 10), 1);
        assert_eq!(round_div(15, 10), 2);
        assert_eq!(round_div(3, 7), 0);
        assert_eq!(round_div(4, 7), 1);
    }

    #[test]
    fn money_needs_two_decimals() {
        assert_eq!(Money::parse("49.00"), Some(Money(4900)));
        assert_eq!(Money::parse("9999999.99"), Some(Money(999_999_999)));
        for bad in ["49", "49.0", "49.000", ".50", "-1.00", "10000000.00"] {
            assert_eq!(Money::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn money_text_keeps_the_sign_below_one_unit() {
        assert_eq!(Money(-5).to_string(), "-0.05");
        assert_eq!(Money(120_450).to_string(), "1204.50");
        assert_eq!(Money(5).signed(), "+0.05");
        assert_eq!(Money(0).signed(), "0.00");
        assert_eq!(Money(-5).signed(), "-0.05");
    }

    #[test]
    fn rate_text_drops_zeros_at_the_end() {
        for (text, shown) in [("0.05", "0.05"), ("2.000", "2"), ("10", "10"), ("0", "0")] {
            assert_eq!(Rate::parse(text).unwrap().to_string(), shown);
        }
    }

    #[test]
    fn percent_stops_at_a_hundred() {
        assert_eq!(Percent::parse("100").unwrap().to_string(), "100.00%");
        assert_eq!(Percent::parse("12.5").unwrap().of(Money(100)), Money(13));
        assert_eq!(Percent::parse("100.01"), None);
    }
}
