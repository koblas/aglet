//! Metered usage: reading its records, dropping repeats, and finding those of a span of days.

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap};

use crate::account::Accounts;
use crate::calendar::{Date, Period};
use crate::catalog::Catalog;
use crate::fields::{FieldSpec, Id, check_names, read, required};
use crate::problem::{Mistake, Problem};
use crate::record::{Located, ParsedFile, Record};

const USE: &[FieldSpec] = &[
    required("id"),
    required("account"),
    required("meter"),
    required("on"),
    required("qty"),
];

/// One measurement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsageRecord {
    pub id: Id,
    pub account: Id,
    pub meter: Id,
    pub on: Date,
    pub quantity: i64,
}

/// All usage without its repeats.
#[derive(Debug, Default)]
pub struct Usage {
    /// By account and then by meter. Each list goes by date and then by read order.
    records: BTreeMap<Id, BTreeMap<Id, Vec<UsageRecord>>>,
    pub repeats: usize,
}

impl UsageRecord {
    /// Checks a record of a usage file on its own.
    pub fn read(record: &Record) -> Result<Self, Mistake> {
        if record.kind != "use" {
            return Err(Mistake::UnknownKind {
                kind: record.kind.to_owned(),
            });
        }
        check_names(record, USE)?;
        Ok(Self {
            id: read(record, "id")?,
            account: read(record, "account")?,
            meter: read(record, "meter")?,
            on: read(record, "on")?,
            quantity: read(record, "qty")?,
        })
    }
}

impl Usage {
    /// Puts the files together, which are in read order. The problems are ids used again with
    /// other values and references to nothing.
    pub fn build(
        files: Vec<ParsedFile<UsageRecord>>,
        catalog: &Catalog,
        accounts: &Accounts,
    ) -> (Self, Vec<Problem>) {
        let mut first_of_id: HashMap<Id, usize> = HashMap::new();
        let mut records: Vec<UsageRecord> = Vec::new();
        let mut repeats = 0;
        let mut problems = Vec::new();
        for ParsedFile {
            file,
            records: read,
            ..
        } in files
        {
            for Located {
                line,
                value: record,
            } in read
            {
                let known = accounts
                    .check_account(&record.account)
                    .and_then(|()| catalog.check_meter(&record.meter));
                let checked = match first_of_id.entry(record.id.clone()) {
                    Entry::Vacant(free) => {
                        free.insert(records.len());
                        records.push(record);
                        known
                    }
                    Entry::Occupied(first) if records[*first.get()] == record => {
                        repeats += 1;
                        known
                    }
                    Entry::Occupied(_) => Err(Mistake::UsageReused {
                        id: record.id.to_string(),
                    }),
                };
                let problem = |mistake| Problem {
                    file: file.clone(),
                    line,
                    mistake,
                };
                problems.extend(checked.err().map(problem));
            }
        }
        (
            Self {
                records: group(records),
                repeats,
            },
            problems,
        )
    }

    /// The records of an account for a meter from one day to another, the last not included.
    pub fn between(&self, account: &Id, meter: &Id, from: Date, to: Date) -> &[UsageRecord] {
        let records = self
            .records
            .get(account)
            .and_then(|meters| meters.get(meter));
        records.map_or(&[], |records| in_days(records, from, to))
    }

    /// The records of an account that are dated in a month, by meter.
    pub fn of_month(&self, account: &Id, period: Period) -> impl Iterator<Item = &UsageRecord> {
        let (from, to) = (period.first_day(), period.next().first_day());
        let lists = self
            .records
            .get(account)
            .into_iter()
            .flat_map(BTreeMap::values);
        lists.flat_map(move |records| in_days(records, from, to))
    }
}

fn group(records: Vec<UsageRecord>) -> BTreeMap<Id, BTreeMap<Id, Vec<UsageRecord>>> {
    let mut groups: BTreeMap<Id, BTreeMap<Id, Vec<UsageRecord>>> = BTreeMap::new();
    for record in records {
        let meters = groups.entry(record.account.clone()).or_default();
        meters.entry(record.meter.clone()).or_default().push(record);
    }
    for list in groups.values_mut().flat_map(BTreeMap::values_mut) {
        list.sort_by_key(|record| record.on);
    }
    groups
}

fn in_days(records: &[UsageRecord], from: Date, to: Date) -> &[UsageRecord] {
    let rest = &records[records.partition_point(|record| record.on < from)..];
    &rest[..rest.partition_point(|record| record.on < to)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::problem::InputFile;
    use crate::record::parse_file;
    use crate::testing::{self, date};

    const CATALOG: &str = "meter id=api name=API unit=call\n";
    const ACCOUNTS: &str = "account id=a name=A region=ON\n";

    #[test]
    fn records_go_by_date_and_then_by_read_order() {
        let input = testing::input(
            CATALOG,
            ACCOUNTS,
            "use id=late account=a meter=api on=2026-01-03 qty=1\n\
             use id=z account=a meter=api on=2026-01-02 qty=1\n\
             use id=b account=a meter=api on=2026-01-02 qty=1\n\
             use id=before account=a meter=api on=2026-01-01 qty=1\n",
        );
        let account = &input.accounts.by_id["a"];
        let meter = &input.catalog.meters["api"];
        let ids = |from, to| -> Vec<&str> {
            let found = input
                .usage
                .between(&account.id, &meter.id, date(from), date(to));
            found.iter().map(|record| record.id.as_str()).collect()
        };
        assert_eq!(ids("2026-01-02", "2026-01-04"), ["z", "b", "late"]);
        assert_eq!(ids("2026-01-02", "2026-01-03"), ["z", "b"]);
        assert_eq!(ids("2026-01-04", "2026-01-04"), [""; 0]);
    }

    #[test]
    fn repeats_are_counted_and_reuse_is_a_problem() {
        let input = testing::input(CATALOG, ACCOUNTS, "");
        let parse = |name: &str, text: &str| {
            parse_file(InputFile::Usage(name.to_owned()), text, UsageRecord::read)
        };
        let files = vec![
            parse(
                "a.txt",
                "use id=1 account=a meter=api on=2026-01-01 qty=5\n\
                 use id=2 account=b meter=no on=2026-01-01 qty=5\n",
            ),
            parse(
                "b.txt",
                "use qty=05 id=1 account=a meter=api on=2026-01-01\n\
                 use id=2 account=b meter=no on=2026-01-01 qty=5\n\
                 use id=1 account=b meter=api on=2026-01-01 qty=5\n",
            ),
        ];
        let (usage, problems) = Usage::build(files, &input.catalog, &input.accounts);
        assert_eq!(usage.repeats, 2);
        let shown: Vec<String> = problems.iter().map(ToString::to_string).collect();
        let expected = [
            "usage/a.txt:2: no such account: b",
            "usage/b.txt:2: no such account: b",
            "usage/b.txt:3: usage 1 reused with other values",
        ];
        assert_eq!(shown, expected);
    }
}
