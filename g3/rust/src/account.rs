//! Accounts, their dated events, and the alerts set on their usage.

use std::collections::BTreeMap;

use crate::calendar::Date;
use crate::catalog::{Catalog, check_known};
use crate::fields::{
    FieldSpec, Id, Region, check_names, optional, read, read_count, read_optional, required,
};
use crate::money::Money;
use crate::problem::{Entity, Mistake, insert_new};
use crate::record::{Located, Record};

const ACCOUNT: &[FieldSpec] = &[
    required("id"),
    required("name"),
    required("region"),
    optional("exempt"),
    optional("terms"),
];
const ALERT: &[FieldSpec] = &[
    required("id"),
    required("account"),
    required("meter"),
    required("above"),
];
const SUBSCRIBE: &[FieldSpec] = &[
    required("account"),
    required("on"),
    required("plan"),
    optional("seats"),
];
/// A `change` that has seats needs no plan.
const CHANGE_OF_SEATS: &[FieldSpec] = &[
    required("account"),
    required("on"),
    optional("plan"),
    optional("seats"),
];
/// A `change` without seats must have a plan.
const CHANGE_OF_PLAN: &[FieldSpec] = &[
    required("account"),
    required("on"),
    required("plan"),
    optional("seats"),
];
const CANCEL: &[FieldSpec] = &[required("account"), required("on")];
const REDEEM: &[FieldSpec] = &[required("account"), required("on"), required("coupon")];
const CREDIT: &[FieldSpec] = &[
    required("account"),
    required("on"),
    required("amount"),
    optional("note"),
];
const EXTRA: &[FieldSpec] = &[
    required("account"),
    required("on"),
    required("amount"),
    required("text"),
];
const PAYMENT: &[FieldSpec] = &[required("account"), required("on"), required("amount")];

#[derive(Clone, Debug)]
pub struct Account {
    pub id: Id,
    pub name: String,
    pub region: Region,
    pub exempt: bool,
    /// The days from the issue of an invoice to the day it is payable.
    pub terms: i64,
    /// By date, and those of one date in the order of the file.
    pub events: Vec<Event>,
}

#[derive(Clone, Debug)]
pub struct Event {
    pub on: Date,
    /// Its line in `accounts.txt`.
    pub line: usize,
    pub kind: EventKind,
}

#[derive(Clone, Debug)]
pub enum EventKind {
    Subscribe {
        plan: Id,
        seats: i64,
    },
    /// What is `None` stays as it was. At least one is there.
    Change {
        plan: Option<Id>,
        seats: Option<i64>,
    },
    Cancel,
    Redeem {
        coupon: Id,
    },
    Credit {
        amount: Money,
        note: Option<String>,
    },
    Extra {
        amount: Money,
        text: String,
    },
    Payment {
        amount: Money,
    },
}

/// Asks to be told when an account's usage of a meter goes above a quantity in a month.
#[derive(Clone, Debug)]
pub struct Alert {
    pub id: Id,
    pub account: Id,
    pub meter: Id,
    pub above: i64,
}

/// One record of `accounts.txt`.
#[derive(Clone, Debug)]
pub enum AccountRecord {
    Account(Account),
    Alert(Alert),
    Event {
        account: Id,
        on: Date,
        kind: EventKind,
    },
}

#[derive(Debug, Default)]
pub struct Accounts {
    pub by_id: BTreeMap<Id, Account>,
    pub alerts: BTreeMap<Id, Alert>,
}

impl AccountRecord {
    /// Checks a record of `accounts.txt` on its own.
    pub fn read(record: &Record) -> Result<Self, Mistake> {
        match record.kind {
            "account" => Account::read(record).map(Self::Account),
            "alert" => Alert::read(record).map(Self::Alert),
            "subscribe" => read_event(record, SUBSCRIBE, |record| {
                Ok(EventKind::Subscribe {
                    plan: read(record, "plan")?,
                    seats: read_seats(record)?.unwrap_or(1),
                })
            }),
            "change" => {
                let has_seats = record.value("seats").is_some();
                let specs = if has_seats {
                    CHANGE_OF_SEATS
                } else {
                    CHANGE_OF_PLAN
                };
                read_event(record, specs, |record| {
                    Ok(EventKind::Change {
                        plan: read_optional(record, "plan")?,
                        seats: read_seats(record)?,
                    })
                })
            }
            "cancel" => read_event(record, CANCEL, |_| Ok(EventKind::Cancel)),
            "redeem" => read_event(record, REDEEM, |record| {
                Ok(EventKind::Redeem {
                    coupon: read(record, "coupon")?,
                })
            }),
            "credit" => read_event(record, CREDIT, |record| {
                Ok(EventKind::Credit {
                    amount: read(record, "amount")?,
                    note: read_optional(record, "note")?,
                })
            }),
            "extra" => read_event(record, EXTRA, |record| {
                Ok(EventKind::Extra {
                    amount: read(record, "amount")?,
                    text: read(record, "text")?,
                })
            }),
            "payment" => read_event(record, PAYMENT, |record| {
                Ok(EventKind::Payment {
                    amount: read(record, "amount")?,
                })
            }),
            kind => Err(Mistake::UnknownKind {
                kind: kind.to_owned(),
            }),
        }
    }
}

fn read_event(
    record: &Record,
    specs: &[FieldSpec],
    read_kind: impl FnOnce(&Record) -> Result<EventKind, Mistake>,
) -> Result<AccountRecord, Mistake> {
    check_names(record, specs)?;
    Ok(AccountRecord::Event {
        account: read(record, "account")?,
        on: read(record, "on")?,
        kind: read_kind(record)?,
    })
}

fn read_seats(record: &Record) -> Result<Option<i64>, Mistake> {
    read_count(record, "seats", 1..=9999)
}

impl Account {
    fn read(record: &Record) -> Result<Self, Mistake> {
        check_names(record, ACCOUNT)?;
        Ok(Self {
            id: read(record, "id")?,
            name: read(record, "name")?,
            region: read(record, "region")?,
            exempt: read_optional(record, "exempt")?.unwrap_or(false),
            terms: read_count(record, "terms", 0..=365)?.unwrap_or(30),
            events: Vec::new(),
        })
    }

    /// The events dated up to `day`, that day included.
    pub fn events_to(&self, day: Date) -> &[Event] {
        &self.events[..self.events.partition_point(|event| event.on <= day)]
    }
}

impl Alert {
    fn read(record: &Record) -> Result<Self, Mistake> {
        check_names(record, ALERT)?;
        Ok(Self {
            id: read(record, "id")?,
            account: read(record, "account")?,
            meter: read(record, "meter")?,
            above: read(record, "above")?,
        })
    }
}

impl EventKind {
    fn check_reference(&self, catalog: &Catalog) -> Result<(), Mistake> {
        match self {
            Self::Subscribe { plan, .. }
            | Self::Change {
                plan: Some(plan), ..
            } => catalog.check_plan(plan),
            Self::Redeem { coupon } => catalog.check_coupon(coupon),
            Self::Change { plan: None, .. }
            | Self::Cancel
            | Self::Credit { .. }
            | Self::Extra { .. }
            | Self::Payment { .. } => Ok(()),
        }
    }
}

impl Accounts {
    /// Puts the records together. The mistakes are keys used twice and references to nothing, each
    /// with its line.
    pub fn build(
        records: Vec<Located<AccountRecord>>,
        catalog: &Catalog,
    ) -> (Self, Vec<Located<Mistake>>) {
        let mut accounts = Self::default();
        let mut events = Vec::new();
        let mut alert_lines = Vec::new();
        let mut mistakes = Vec::new();
        for Located { line, value } in records {
            let added = match value {
                AccountRecord::Account(account) => insert_new(
                    &mut accounts.by_id,
                    Entity::Account,
                    account.id.clone(),
                    account,
                ),
                AccountRecord::Alert(alert) => {
                    let id = alert.id.clone();
                    insert_new(&mut accounts.alerts, Entity::Alert, id.clone(), alert)
                        .map(|()| alert_lines.push(Located { line, value: id }))
                }
                AccountRecord::Event { account, on, kind } => {
                    events.push((account, Event { on, line, kind }));
                    Ok(())
                }
            };
            mistakes.extend(added.err().map(|value| Located { line, value }));
        }
        // An event or an alert may stand before its account, so both wait for all records.
        for Located { line, value: id } in alert_lines {
            let alert = &accounts.alerts[&id];
            let known = accounts
                .check_account(&alert.account)
                .and_then(|()| catalog.check_meter(&alert.meter));
            mistakes.extend(known.err().map(|value| Located { line, value }));
        }
        for (id, event) in events {
            let line = event.line;
            let known = accounts
                .check_account(&id)
                .and_then(|()| event.kind.check_reference(catalog));
            mistakes.extend(known.err().map(|value| Located { line, value }));
            if let Some(account) = accounts.by_id.get_mut(&id) {
                account.events.push(event);
            }
        }
        for account in accounts.by_id.values_mut() {
            account.events.sort_by_key(|event| event.on);
        }
        (accounts, mistakes)
    }

    pub fn check_account(&self, id: &Id) -> Result<(), Mistake> {
        check_known(&self.by_id, Entity::Account, id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::problem::InputFile;
    use crate::record::parse_file;
    use crate::testing::{self, record};

    fn mistake(line: &str) -> String {
        record(line, AccountRecord::read).unwrap_err().to_string()
    }

    #[test]
    fn a_change_needs_a_plan_or_seats() {
        assert_eq!(mistake("change account=a on=never"), "missing field: plan");
        assert_eq!(mistake("change on=2026-01-01"), "missing field: account");
        assert_eq!(
            mistake("change account=a on=2026-01-01 seats=0"),
            "bad seats: \"0\""
        );
        assert!(
            record(
                "change account=a on=2026-01-01 seats=2",
                AccountRecord::read
            )
            .is_ok()
        );
    }

    #[test]
    fn kinds_of_other_files_are_unknown() {
        assert_eq!(mistake("plan id=a"), "unknown record kind: plan");
    }

    #[test]
    fn events_go_by_date_and_then_by_line() {
        let input = testing::input(
            "",
            "extra account=a on=2026-02-02 amount=1.00 text=third\n\
             extra account=a on=2026-02-01 amount=1.00 text=first\n\
             extra account=a on=2026-02-01 amount=1.00 text=second\n\
             account id=a name=A region=ON\n",
            "",
        );
        let account = &input.accounts.by_id["a"];
        let lines = |events: &[Event]| events.iter().map(|e| e.line).collect::<Vec<_>>();
        assert_eq!(lines(&account.events), [2, 3, 1]);
        assert_eq!(
            lines(account.events_to(testing::date("2026-02-01"))),
            [2, 3]
        );
    }

    #[test]
    fn the_account_is_looked_up_before_the_plan() {
        let text = "subscribe account=a on=2026-01-01 plan=p\n\
                    subscribe account=b on=2026-01-01 plan=p\n\
                    alert id=x account=b meter=m above=1\n\
                    alert id=x account=a meter=m above=1\n\
                    account id=b name=B region=ON\n";
        let parsed = parse_file(InputFile::Accounts, text, AccountRecord::read);
        let (_, mistakes) = Accounts::build(parsed.records, &Catalog::default());
        let mut shown: Vec<String> = mistakes
            .iter()
            .map(|m| format!("{} {}", m.line, m.value))
            .collect();
        shown.sort();
        let expected = [
            "1 no such account: a",
            "2 no such plan: p",
            "3 no such meter: m",
            "4 duplicate alert: x",
        ];
        assert_eq!(shown, expected);
    }
}
