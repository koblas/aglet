//! The usage in a part of a segment: its quantity, and how much of that is charged.

use crate::calendar::Period;
use crate::catalog::{Aggregation, Charge, Meter};
use crate::input::Input;
use crate::timeline::{self, Part};
use crate::usage::UsageRecord;

/// The counted usage of one charge in one part.
#[derive(Clone, Copy, Debug)]
pub struct Rated<'a> {
    /// The records that count, by date and then by read order. There is at least one.
    pub records: &'a [UsageRecord],
    pub quantity: i64,
    /// The units that are free.
    pub allowance: i64,
    pub billable: i64,
}

/// Works out what a list of records in the order of their dates comes to. No records, no result.
fn aggregate(aggregation: Aggregation, records: &[UsageRecord]) -> Option<i64> {
    let last = records.last()?;
    let quantities = records.iter().map(|record| record.quantity);
    match aggregation {
        Aggregation::Sum => Some(quantities.sum()),
        Aggregation::Max => quantities.max(),
        Aggregation::Last => Some(last.quantity),
    }
}

/// Rates an account's usage by a charge. `records` are those of the charge's meter on the days of
/// the part that are not trial days.
pub fn rate<'a>(
    part: &Part,
    charge: &Charge,
    meter: &Meter,
    records: &'a [UsageRecord],
) -> Option<Rated<'a>> {
    let quantity = aggregate(meter.aggregation, records)?;
    let allowance = charge.included * part.days() / part.days_in_month;
    Some(Rated {
        records,
        quantity,
        allowance,
        billable: (quantity - allowance).max(0),
    })
}

/// The usage records of a month that no plan charges for: on their day the account had none, or
/// one without a charge for their meter.
pub fn unrated(input: &Input, period: Period) -> Vec<&UsageRecord> {
    let mut unrated = Vec::new();
    for account in input.accounts.by_id.values() {
        let segments = timeline::segments(account, &input.catalog);
        let is_rated = |record: &UsageRecord| {
            let segment = segments.iter().find(|segment| segment.contains(record.on));
            segment.is_some_and(|segment| {
                let mut charges = input.catalog.charges_of(segment.subscription.plan);
                charges.any(|charge| charge.meter == record.meter)
            })
        };
        let records = input.usage.of_month(&account.id, period);
        unrated.extend(records.filter(|record| !is_rated(record)));
    }
    unrated
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{self, period};

    const CATALOG: &str = "meter id=sum name=S unit=u\n\
                           meter id=max name=M unit=u agg=max\n\
                           meter id=last name=L unit=u agg=last\n\
                           meter id=free name=F unit=u\n\
                           plan id=p name=P fee=1.00 trial=2\n\
                           charge plan=p meter=sum model=flat rate=1 included=100\n\
                           charge plan=p meter=max model=flat rate=1\n\
                           charge plan=p meter=last model=flat rate=1\n";
    const ACCOUNTS: &str = "account id=a name=A region=ON\n\
                            subscribe account=a on=2026-01-02 plan=p\n\
                            cancel account=a on=2026-01-12\n";

    fn usage(meter: &str, days_and_quantities: &[(i64, i64)]) -> String {
        let line = |(n, (day, qty)): (usize, &(i64, i64))| {
            format!("use id={meter}-{n} account=a meter={meter} on=2026-01-{day:02} qty={qty}\n")
        };
        days_and_quantities.iter().enumerate().map(line).collect()
    }

    fn rated(input: &Input, meter: &str) -> (i64, i64, i64) {
        let account = &input.accounts.by_id["a"];
        let part = timeline::segments(account, &input.catalog)[0]
            .part_in(period("2026-01"))
            .unwrap();
        let charge = input
            .catalog
            .charges
            .iter()
            .find(|c| c.meter.as_str() == meter)
            .unwrap();
        let meter = &input.catalog.meters[meter];
        let records = input
            .usage
            .between(&account.id, &meter.id, part.charged_from, part.end);
        let rated = rate(&part, charge, meter, records).unwrap();
        (rated.quantity, rated.allowance, rated.billable)
    }

    #[test]
    fn each_aggregation_makes_its_quantity() {
        let days = [(11, 7), (5, 40), (11, 9)];
        let text = ["sum", "max", "last"]
            .map(|meter| usage(meter, &days))
            .concat();
        let input = testing::input(CATALOG, ACCOUNTS, &text);
        // The allowance is 100 * 10 / 31, rounded down, and counts the trial days.
        assert_eq!(rated(&input, "sum"), (56, 32, 24));
        assert_eq!(rated(&input, "max"), (40, 0, 40));
        assert_eq!(rated(&input, "last"), (9, 0, 9));
    }

    #[test]
    fn billable_is_never_below_zero() {
        let input = testing::input(CATALOG, ACCOUNTS, &usage("sum", &[(5, 31)]));
        assert_eq!(rated(&input, "sum"), (31, 32, 0));
    }

    #[test]
    fn a_record_on_a_trial_day_is_not_unrated() {
        let text = usage("sum", &[(1, 1), (2, 1), (11, 1), (12, 1)]) + &usage("free", &[(5, 1)]);
        let input = testing::input(CATALOG, ACCOUNTS, &text);
        let ids: Vec<&str> = unrated(&input, period("2026-01"))
            .iter()
            .map(|record| record.id.as_str())
            .collect();
        assert_eq!(ids, ["free-0", "sum-0", "sum-3"]);
        assert!(unrated(&input, period("2026-02")).is_empty());
    }
}
