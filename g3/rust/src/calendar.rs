//! Days and months of the Gregorian calendar.

use std::fmt;

use crate::digits;

const MONTHS_IN_YEAR: i64 = 12;

/// A calendar month.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Period {
    year: i64,
    month: i64,
}

/// A day.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Date {
    period: Period,
    day: i64,
}

impl Period {
    /// Reads `YYYY-MM`, 2000 to 2099.
    pub fn parse(text: &str) -> Option<Self> {
        let (year, month) = text.split_once('-')?;
        if year.len() != 4 || month.len() != 2 {
            return None;
        }
        let period = Self {
            year: digits::whole(year, 4)?,
            month: digits::whole(month, 2)?,
        };
        let real = (2000..=2099).contains(&period.year) && (1..=12).contains(&period.month);
        real.then_some(period)
    }

    pub fn next(self) -> Self {
        Self::from_index(self.index() + 1)
    }

    pub fn previous(self) -> Self {
        Self::from_index(self.index() - 1)
    }

    /// How many months this one is after `earlier`; negative when it is before.
    pub fn months_since(self, earlier: Self) -> i64 {
        self.index() - earlier.index()
    }

    pub fn first_day(self) -> Date {
        Date {
            period: self,
            day: 1,
        }
    }

    pub fn last_day(self) -> Date {
        Date {
            period: self,
            day: self.days(),
        }
    }

    /// The number of days in the month.
    pub fn days(self) -> i64 {
        match self.month {
            2 if self.is_in_leap_year() => 29,
            2 => 28,
            4 | 6 | 9 | 11 => 30,
            _ => 31,
        }
    }

    fn is_in_leap_year(self) -> bool {
        self.year % 4 == 0 && (self.year % 100 != 0 || self.year % 400 == 0)
    }

    fn index(self) -> i64 {
        self.year * MONTHS_IN_YEAR + self.month - 1
    }

    fn from_index(index: i64) -> Self {
        Self {
            year: index / MONTHS_IN_YEAR,
            month: index % MONTHS_IN_YEAR + 1,
        }
    }
}

impl fmt::Display for Period {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}", self.year, self.month)
    }
}

impl Date {
    /// Reads `YYYY-MM-DD`, a real day of 2000 to 2099.
    pub fn parse(text: &str) -> Option<Self> {
        let (period, day) = text.rsplit_once('-')?;
        if day.len() != 2 {
            return None;
        }
        let date = Self {
            period: Period::parse(period)?,
            day: digits::whole(day, 2)?,
        };
        (1..=date.period.days()).contains(&date.day).then_some(date)
    }

    pub fn period(self) -> Period {
        self.period
    }

    pub fn plus_days(self, days: i64) -> Self {
        let mut date = Self {
            day: self.day + days,
            ..self
        };
        while date.day > date.period.days() {
            date = Self {
                day: date.day - date.period.days(),
                period: date.period.next(),
            };
        }
        date
    }

    pub fn previous(self) -> Self {
        if self.day > 1 {
            Self {
                day: self.day - 1,
                ..self
            }
        } else {
            self.period.previous().last_day()
        }
    }

    /// How many days this one is after `earlier`; negative when it is before.
    pub fn days_since(self, earlier: Self) -> i64 {
        self.ordinal() - earlier.ordinal()
    }

    /// The number of the day, counted from the start of year 1.
    fn ordinal(self) -> i64 {
        let Period { year, month } = self.period;
        let years = year - 1;
        let before_year = years * 365 + years / 4 - years / 100 + years / 400;
        let before_month: i64 = (1..month).map(|month| Period { year, month }.days()).sum();
        before_year + before_month + self.day
    }
}

impl fmt::Display for Date {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}-{:02}", self.period, self.day)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(text: &str) -> Date {
        Date::parse(text).unwrap()
    }

    #[test]
    fn only_real_days_are_read() {
        assert!(Date::parse("2000-02-29").is_some());
        assert!(Date::parse("2028-02-29").is_some());
        for bad in [
            "2026-02-29",
            "2026-04-31",
            "2026-13-01",
            "2026-00-10",
            "1999-12-31",
            "2100-01-01",
        ] {
            assert_eq!(Date::parse(bad), None, "{bad}");
        }
        for bad in [
            "2026-1-01",
            "2026-01-1",
            "2026-01",
            "2026-01-00",
            "2026-01-01-",
            "",
        ] {
            assert_eq!(Date::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn days_are_added_over_months_and_years() {
        assert_eq!(date("2028-02-28").plus_days(2), date("2028-03-01"));
        assert_eq!(date("2026-12-31").plus_days(365), date("2027-12-31"));
        assert_eq!(date("2099-12-31").plus_days(1).to_string(), "2100-01-01");
        assert_eq!(date("2028-03-01").previous(), date("2028-02-29"));
    }

    #[test]
    fn days_since_is_the_inverse_of_plus_days() {
        let start = date("2027-12-15");
        for days in [0, 1, 17, 77, 365] {
            assert_eq!(start.plus_days(days).days_since(start), days);
            assert_eq!(start.days_since(start.plus_days(days)), -days);
        }
    }

    #[test]
    fn periods_follow_each_other_over_the_year() {
        let december = Period::parse("2026-12").unwrap();
        assert_eq!(december.next().to_string(), "2027-01");
        assert_eq!(december.next().previous(), december);
        assert_eq!(december.next().next().months_since(december), 2);
        assert_eq!(december.last_day(), date("2026-12-31"));
    }
}
