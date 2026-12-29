//! What can be wrong with the input, and where.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;
use std::fmt;

/// An input file, by its place below the input directory. They sort in the order they are read.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum InputFile {
    Catalog,
    Accounts,
    Usage(String),
}

impl fmt::Display for InputFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Catalog => f.write_str("catalog.txt"),
            Self::Accounts => f.write_str("accounts.txt"),
            Self::Usage(name) => write!(f, "usage/{name}"),
        }
    }
}

/// A line of input that is wrong. Problems sort by file and then by line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub file: InputFile,
    pub line: usize,
    pub mistake: Mistake,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}: {}", self.file, self.line, self.mistake)
    }
}

/// Puts problems in the order they are printed in.
pub fn sort(problems: &mut [Problem]) {
    problems.sort_by(|a, b| (&a.file, a.line).cmp(&(&b.file, b.line)));
}

/// The kinds of thing that have a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entity {
    Meter,
    Plan,
    Charge,
    Coupon,
    Tax,
    Account,
    Alert,
}

impl fmt::Display for Entity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Meter => "meter",
            Self::Plan => "plan",
            Self::Charge => "charge",
            Self::Coupon => "coupon",
            Self::Tax => "tax",
            Self::Account => "account",
            Self::Alert => "alert",
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mistake {
    ExpectedKind,
    MalformedField { column: usize },
    FieldTwice { name: String },
    UnknownKind { kind: String },
    UnknownField { name: String },
    MissingField { name: &'static str },
    BadValue { name: &'static str, value: String },
    Duplicate { entity: Entity, key: String },
    UsageReused { id: String },
    NoSuch { entity: Entity, id: String },
    AlreadySubscribed,
    NotSubscribed,
    CouponRedeemed { id: String },
}

impl fmt::Display for Mistake {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ExpectedKind => f.write_str("expected a record kind"),
            Self::MalformedField { column } => write!(f, "malformed field at column {column}"),
            Self::FieldTwice { name } => write!(f, "field {name} given twice"),
            Self::UnknownKind { kind } => write!(f, "unknown record kind: {kind}"),
            Self::UnknownField { name } => write!(f, "unknown field: {name}"),
            Self::MissingField { name } => write!(f, "missing field: {name}"),
            Self::BadValue { name, value } => write!(f, "bad {name}: \"{value}\""),
            Self::Duplicate { entity, key } => write!(f, "duplicate {entity}: {key}"),
            Self::UsageReused { id } => write!(f, "usage {id} reused with other values"),
            Self::NoSuch { entity, id } => write!(f, "no such {entity}: {id}"),
            Self::AlreadySubscribed => f.write_str("already subscribed"),
            Self::NotSubscribed => f.write_str("not subscribed"),
            Self::CouponRedeemed { id } => write!(f, "coupon already redeemed: {id}"),
        }
    }
}

/// Adds a value under a key that must be new. A value that is there already stays.
pub fn insert_new<K: Ord + fmt::Display, V>(
    map: &mut BTreeMap<K, V>,
    entity: Entity,
    key: K,
    value: V,
) -> Result<(), Mistake> {
    match map.entry(key) {
        Entry::Occupied(taken) => Err(Mistake::Duplicate {
            entity,
            key: taken.key().to_string(),
        }),
        Entry::Vacant(free) => {
            free.insert(value);
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn problems_sort_by_file_and_line() {
        let at = |file: InputFile, line| Problem {
            file,
            line,
            mistake: Mistake::NotSubscribed,
        };
        let usage = |name: &str| InputFile::Usage(name.to_owned());
        let mut problems = vec![
            at(usage("b.txt"), 1),
            at(usage("a.txt"), 10),
            at(usage("a.txt"), 9),
            at(InputFile::Accounts, 3),
            at(InputFile::Catalog, 7),
        ];
        sort(&mut problems);
        let places: Vec<String> = problems
            .iter()
            .map(|p| format!("{}:{}", p.file, p.line))
            .collect();
        let expected = [
            "catalog.txt:7",
            "accounts.txt:3",
            "usage/a.txt:9",
            "usage/a.txt:10",
            "usage/b.txt:1",
        ];
        assert_eq!(places, expected);
    }

    #[test]
    fn a_bad_value_is_shown_between_quotes() {
        let mistake = Mistake::BadValue {
            name: "unit",
            value: "a \"b\"".to_owned(),
        };
        let problem = Problem {
            file: InputFile::Catalog,
            line: 2,
            mistake,
        };
        assert_eq!(problem.to_string(), r#"catalog.txt:2: bad unit: "a "b"""#);
    }

    #[test]
    fn the_first_value_of_a_key_stays() {
        let mut map = BTreeMap::new();
        assert_eq!(insert_new(&mut map, Entity::Plan, "pro", 1), Ok(()));
        let duplicate = Mistake::Duplicate {
            entity: Entity::Plan,
            key: "pro".to_owned(),
        };
        assert_eq!(insert_new(&mut map, Entity::Plan, "pro", 2), Err(duplicate));
        assert_eq!(map["pro"], 1);
    }
}
