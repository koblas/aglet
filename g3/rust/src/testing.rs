//! What the tests of several modules need: small inputs written as text.

use crate::calendar::{Date, Period};
use crate::input::Input;
use crate::load;
use crate::money::Money;
use crate::problem::{InputFile, Mistake};
use crate::record::{Record, parse_file};

/// Loads an input that must be right.
pub fn input(catalog: &str, accounts: &str, usage: &str) -> Input {
    match load::from_texts(catalog, accounts, &[("a.txt", usage)]) {
        Ok(loaded) => loaded.input,
        Err(problems) => panic!("the input has problems: {problems:?}"),
    }
}

/// Reads the one record that `line` holds.
pub fn record<T>(line: &str, read: impl Fn(&Record) -> Result<T, Mistake>) -> Result<T, Mistake> {
    let mut parsed = parse_file(InputFile::Catalog, line, read);
    match parsed.problems.pop() {
        Some(problem) => Err(problem.mistake),
        None => Ok(parsed.records.pop().unwrap().value),
    }
}

pub fn date(text: &str) -> Date {
    Date::parse(text).unwrap()
}

pub fn period(text: &str) -> Period {
    Period::parse(text).unwrap()
}

pub fn money(text: &str) -> Money {
    Money::parse(text).unwrap()
}
