//! The types that the values of fields have, and reading them from a record.

use std::borrow::Borrow;
use std::fmt;
use std::ops::RangeInclusive;

use crate::calendar::Date;
use crate::digits;
use crate::money::{Cost, Money, Percent, Rate};
use crate::problem::Mistake;
use crate::record::Record;

/// The most a `count` can be.
pub const MAX_COUNT: i64 = 999_999_999;

/// A type that the value of a field can have.
pub trait Value: Sized {
    /// Reads the value, or gives `None` when the text is not of this type.
    fn parse(text: &str) -> Option<Self>;
}

/// The name of a thing in the input: 1 to 24 of `a`–`z`, `0`–`9` and `-`, not `-` first.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Id(String);

/// A tax region: two capital letters.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Region(String);

/// Rates by quantity: each bound is above the one before it, and the last rate has none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tiers {
    bounded: Vec<(i64, Rate)>,
    last: Rate,
}

/// The units that fall into one tier.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TierUnits {
    /// The place of the tier, from 1.
    pub number: usize,
    pub units: i64,
    pub rate: Rate,
}

impl Id {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Borrow<str> for Id {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Value for Id {
    fn parse(text: &str) -> Option<Self> {
        let allowed = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-';
        let good =
            (1..=24).contains(&text.len()) && !text.starts_with('-') && text.bytes().all(allowed);
        good.then(|| Self(text.to_owned()))
    }
}

impl Region {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Region {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Value for Region {
    fn parse(text: &str) -> Option<Self> {
        let good = text.len() == 2 && text.bytes().all(|b| b.is_ascii_uppercase());
        good.then(|| Self(text.to_owned()))
    }
}

/// Free text of 1 to 60 characters.
impl Value for String {
    fn parse(text: &str) -> Option<Self> {
        (1..=60)
            .contains(&text.chars().count())
            .then(|| text.to_owned())
    }
}

/// A `count`: a whole number of up to 9 digits.
impl Value for i64 {
    fn parse(text: &str) -> Option<Self> {
        digits::whole(text, 9)
    }
}

/// A `flag`.
impl Value for bool {
    fn parse(text: &str) -> Option<Self> {
        match text {
            "yes" => Some(true),
            "no" => Some(false),
            _ => None,
        }
    }
}

impl Value for Money {
    fn parse(text: &str) -> Option<Self> {
        Self::parse(text)
    }
}

impl Value for Rate {
    fn parse(text: &str) -> Option<Self> {
        Self::parse(text)
    }
}

impl Value for Percent {
    fn parse(text: &str) -> Option<Self> {
        Self::parse(text)
    }
}

impl Value for Date {
    fn parse(text: &str) -> Option<Self> {
        Self::parse(text)
    }
}

impl Value for Tiers {
    fn parse(text: &str) -> Option<Self> {
        let (bounded, last) = match text.rsplit_once(',') {
            Some((bounded, last)) => (bounded.split(',').collect(), last),
            None => (Vec::new(), text),
        };
        let bounded = bounded
            .into_iter()
            .map(|tier| {
                let (bound, rate) = tier.split_once(':')?;
                Some((<i64 as Value>::parse(bound)?, Rate::parse(rate)?))
            })
            .collect::<Option<Vec<_>>>()?;
        let last = Rate::parse(last.strip_prefix("*:")?)?;
        let rising = bounded.is_sorted_by(|(low, _), (high, _)| low < high);
        let positive = bounded.first().is_none_or(|(bound, _)| *bound >= 1);
        (rising && positive).then_some(Self { bounded, last })
    }
}

impl Tiers {
    /// The rate of the first tier whose bound is not below `quantity`.
    pub fn rate_at(&self, quantity: i64) -> Rate {
        let tier = self.bounded.iter().find(|(bound, _)| *bound >= quantity);
        tier.map_or(self.last, |(_, rate)| *rate)
    }

    /// Fills the tiers in turn with `quantity` units. Tiers that take none are left out.
    pub fn fill(&self, quantity: i64) -> Vec<TierUnits> {
        let tiers = self.bounded.iter().copied().chain([(i64::MAX, self.last)]);
        let mut below = 0;
        let mut filled = Vec::new();
        for (number, (bound, rate)) in (1..).zip(tiers) {
            if quantity <= below {
                break;
            }
            filled.push(TierUnits {
                number,
                units: quantity.min(bound) - below,
                rate,
            });
            below = bound;
        }
        filled
    }
}

impl TierUnits {
    pub fn cost(self) -> Cost {
        self.rate.cost_of(self.units)
    }
}

/// A field that a kind of record has.
#[derive(Clone, Copy, Debug)]
pub struct FieldSpec {
    name: &'static str,
    required: bool,
}

pub const fn required(name: &'static str) -> FieldSpec {
    FieldSpec {
        name,
        required: true,
    }
}

pub const fn optional(name: &'static str) -> FieldSpec {
    FieldSpec {
        name,
        required: false,
    }
}

/// Checks that a record has no fields but those of its kind, and all that its kind requires.
pub fn check_names(record: &Record, specs: &[FieldSpec]) -> Result<(), Mistake> {
    let known = |name: &str| specs.iter().any(|spec| spec.name == name);
    if let Some(field) = record.fields.iter().find(|field| !known(field.name)) {
        return Err(Mistake::UnknownField {
            name: field.name.to_owned(),
        });
    }
    match specs
        .iter()
        .find(|spec| spec.required && record.value(spec.name).is_none())
    {
        Some(spec) => Err(Mistake::MissingField { name: spec.name }),
        None => Ok(()),
    }
}

/// Reads the value of a field that must be there.
pub fn read<T: Value>(record: &Record, name: &'static str) -> Result<T, Mistake> {
    read_optional(record, name)?.ok_or(Mistake::MissingField { name })
}

/// Reads the value of a field that may be left out.
pub fn read_optional<T: Value>(record: &Record, name: &'static str) -> Result<Option<T>, Mistake> {
    read_with(record, name, T::parse)
}

/// Reads a `count` within a range, from a field that may be left out.
pub fn read_count(
    record: &Record,
    name: &'static str,
    range: RangeInclusive<i64>,
) -> Result<Option<i64>, Mistake> {
    read_with(record, name, |text| {
        <i64 as Value>::parse(text).filter(|count| range.contains(count))
    })
}

fn read_with<T>(
    record: &Record,
    name: &'static str,
    parse: impl FnOnce(&str) -> Option<T>,
) -> Result<Option<T>, Mistake> {
    let Some(text) = record.value(name) else {
        return Ok(None);
    };
    match parse(text) {
        Some(value) => Ok(Some(value)),
        None => Err(Mistake::BadValue {
            name,
            value: text.to_owned(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::record;

    #[test]
    fn ids_have_a_length_and_an_alphabet() {
        assert!(Id::parse("a").is_some());
        assert!(Id::parse(&"9".repeat(24)).is_some());
        for bad in ["", "-a", "A", "a_b", "a b", &"a".repeat(25)] {
            assert_eq!(Id::parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn texts_and_regions_have_a_length() {
        assert!(<String as Value>::parse(&"x".repeat(60)).is_some());
        assert_eq!(<String as Value>::parse(&"x".repeat(61)), None);
        assert_eq!(<String as Value>::parse(""), None);
        assert!(Region::parse("ON").is_some());
        assert_eq!(Region::parse("on"), None);
        assert_eq!(Region::parse("ONT"), None);
    }

    #[test]
    fn tier_bounds_rise_to_a_star() {
        assert!(Tiers::parse("*:1").is_some());
        assert!(Tiers::parse("1:0.05,1000:0.04,*:0.03").is_some());
        for bad in [
            "",
            "*",
            "10:1",
            "0:1,*:1",
            "10:1,10:2,*:3",
            "*:1,*:2",
            "10:1,*:2,",
            ",*:1",
            "10,*:1",
        ] {
            assert_eq!(Tiers::parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_tier_holds_its_own_bound() {
        let tiers = Tiers::parse("10:3,20:2,*:1").unwrap();
        let units = |quantity| -> Vec<(usize, i64)> {
            tiers
                .fill(quantity)
                .iter()
                .map(|tier| (tier.number, tier.units))
                .collect()
        };
        assert_eq!(units(0), []);
        assert_eq!(units(10), [(1, 10)]);
        assert_eq!(units(11), [(1, 10), (2, 1)]);
        assert_eq!(units(25), [(1, 10), (2, 10), (3, 5)]);
        assert_eq!(tiers.rate_at(10).to_string(), "3");
        assert_eq!(tiers.rate_at(11).to_string(), "2");
        assert_eq!(tiers.rate_at(21).to_string(), "1");
    }

    #[test]
    fn unknown_names_come_before_missing_ones() {
        let specs = [required("id"), required("name"), optional("agg")];
        let check = |line: &str| record(line, |record| check_names(record, &specs));
        assert_eq!(check("k name=a id=b"), Ok(()));
        assert_eq!(
            check("k x=1 y=2"),
            Err(Mistake::UnknownField {
                name: "x".to_owned()
            })
        );
        assert_eq!(
            check("k agg=sum"),
            Err(Mistake::MissingField { name: "id" })
        );
    }

    #[test]
    fn counts_are_held_to_their_range() {
        let seats = |line: &str| record(line, |record| read_count(record, "seats", 1..=9999));
        assert_eq!(seats("k"), Ok(None));
        assert_eq!(seats("k seats=0009"), Ok(Some(9)));
        let bad = Mistake::BadValue {
            name: "seats",
            value: "0".to_owned(),
        };
        assert_eq!(seats("k seats=0"), Err(bad));
    }
}
