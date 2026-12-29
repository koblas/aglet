//! An account's subscriptions over time, cut into segments of one plan and one number of seats.

use std::collections::BTreeSet;

use crate::account::{Account, Event, EventKind};
use crate::calendar::{Date, Period};
use crate::catalog::{Catalog, Plan};
use crate::problem::Mistake;
use crate::record::Located;

/// What an account is subscribed to on some day.
#[derive(Clone, Copy, Debug)]
pub struct Subscription<'a> {
    pub plan: &'a Plan,
    pub seats: i64,
    /// The first day after the trial. Without a trial it is the day of the `subscribe`.
    pub trial_end: Date,
}

/// A span of days with one plan and one number of seats. It has at least one day.
#[derive(Clone, Copy, Debug)]
pub struct Segment<'a> {
    pub subscription: Subscription<'a>,
    start: Date,
    /// The first day after it, if it ends.
    end: Option<Date>,
}

/// The days of a segment in one month. There is at least one.
#[derive(Clone, Copy, Debug)]
pub struct Part<'a> {
    pub plan: &'a Plan,
    pub seats: i64,
    pub start: Date,
    /// The first day that is not a trial day, or `end` when all are.
    pub charged_from: Date,
    /// The first day after the part.
    pub end: Date,
    pub days_in_month: i64,
}

impl<'a> Subscription<'a> {
    /// The subscription after an event. Events of other kinds leave it as it is.
    pub fn after(
        current: Option<Self>,
        event: &Event,
        catalog: &'a Catalog,
    ) -> Result<Option<Self>, Mistake> {
        match &event.kind {
            EventKind::Subscribe { plan, seats } => {
                if current.is_some() {
                    return Err(Mistake::AlreadySubscribed);
                }
                let plan = &catalog.plans[plan];
                let trial_end = event.on.plus_days(plan.trial_days);
                Ok(Some(Self {
                    plan,
                    seats: *seats,
                    trial_end,
                }))
            }
            EventKind::Change { plan, seats } => {
                let current = current.ok_or(Mistake::NotSubscribed)?;
                Ok(Some(Self {
                    plan: plan
                        .as_ref()
                        .map_or(current.plan, |plan| &catalog.plans[plan]),
                    seats: seats.unwrap_or(current.seats),
                    ..current
                }))
            }
            EventKind::Cancel => current.map(|_| None).ok_or(Mistake::NotSubscribed),
            EventKind::Redeem { .. }
            | EventKind::Credit { .. }
            | EventKind::Extra { .. }
            | EventKind::Payment { .. } => Ok(current),
        }
    }
}

/// Finds the events that do not follow from the ones before them. Such an event is skipped.
pub fn check(account: &Account, catalog: &Catalog) -> Vec<Located<Mistake>> {
    let mut mistakes = Vec::new();
    let mut subscription = None;
    let mut redeemed = BTreeSet::new();
    for event in &account.events {
        let result = match &event.kind {
            EventKind::Redeem { coupon } if !redeemed.insert(coupon) => {
                Err(Mistake::CouponRedeemed {
                    id: coupon.to_string(),
                })
            }
            _ => Subscription::after(subscription, event, catalog),
        };
        match result {
            Ok(next) => subscription = next,
            Err(value) => mistakes.push(Located {
                line: event.line,
                value,
            }),
        }
    }
    mistakes
}

/// The segments of an account whose events passed [`check`], by date.
pub fn segments<'a>(account: &Account, catalog: &'a Catalog) -> Vec<Segment<'a>> {
    let mut segments = Vec::new();
    let mut open: Option<Segment<'a>> = None;
    for event in &account.events {
        let cuts = matches!(
            event.kind,
            EventKind::Subscribe { .. } | EventKind::Change { .. } | EventKind::Cancel
        );
        if !cuts {
            continue;
        }
        let current = open.map(|segment| segment.subscription);
        let Ok(next) = Subscription::after(current, event, catalog) else {
            continue;
        };
        if let Some(segment) = open.filter(|segment| segment.start < event.on) {
            segments.push(Segment {
                end: Some(event.on),
                ..segment
            });
        }
        open = next.map(|subscription| Segment {
            subscription,
            start: event.on,
            end: None,
        });
    }
    segments.extend(open);
    segments
}

impl<'a> Segment<'a> {
    pub fn contains(&self, day: Date) -> bool {
        self.start <= day && self.end.is_none_or(|end| day < end)
    }

    /// The days of the segment in a month, if it has any there.
    pub fn part_in(&self, period: Period) -> Option<Part<'a>> {
        let month_end = period.next().first_day();
        let start = self.start.max(period.first_day());
        let end = self.end.map_or(month_end, |end| end.min(month_end));
        (start < end).then(|| Part {
            plan: self.subscription.plan,
            seats: self.subscription.seats,
            start,
            charged_from: self.subscription.trial_end.clamp(start, end),
            end,
            days_in_month: period.days(),
        })
    }
}

impl Part<'_> {
    /// The number of days, trial days included.
    pub fn days(&self) -> i64 {
        self.end.days_since(self.start)
    }

    /// The number of days that are not trial days.
    pub fn charged_days(&self) -> i64 {
        self.end.days_since(self.charged_from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::Input;
    use crate::load;
    use crate::testing::{self, period};

    const CATALOG: &str = "plan id=p name=P fee=1.00 trial=10\n\
                           plan id=q name=Q fee=1.00\n\
                           coupon id=c kind=percent value=1\n";

    fn input(events: &str) -> Input {
        testing::input(
            CATALOG,
            &format!("account id=a name=A region=ON\n{events}"),
            "",
        )
    }

    /// The parts of a month as `<plan> <seats> <days> <charged days>`.
    fn parts(input: &Input, month: &str) -> Vec<String> {
        segments(&input.accounts.by_id["a"], &input.catalog)
            .iter()
            .filter_map(|segment| segment.part_in(period(month)))
            .map(|p| {
                format!(
                    "{} {} {} {}",
                    p.plan.id,
                    p.seats,
                    p.days(),
                    p.charged_days()
                )
            })
            .collect()
    }

    #[test]
    fn a_change_keeps_the_trial_of_the_subscribe() {
        let input = input(
            "subscribe account=a on=2026-01-25 plan=p seats=2\n\
             change account=a on=2026-01-30 plan=q\n",
        );
        assert_eq!(parts(&input, "2026-01"), ["p 2 5 0", "q 2 2 0"]);
        assert_eq!(parts(&input, "2026-02"), ["q 2 28 25"]);
        assert_eq!(parts(&input, "2025-12"), [""; 0]);
    }

    #[test]
    fn a_segment_of_no_days_is_dropped() {
        let input = input(
            "subscribe account=a on=2026-01-01 plan=q\n\
             change account=a on=2026-01-11 seats=5\n\
             cancel account=a on=2026-01-11\n\
             subscribe account=a on=2026-01-11 plan=p\n",
        );
        assert_eq!(parts(&input, "2026-01"), ["q 1 10 10", "p 1 21 11"]);
    }

    #[test]
    fn the_day_of_a_cancel_is_not_held() {
        let input = input(
            "subscribe account=a on=2026-01-01 plan=q\n\
             cancel account=a on=2026-02-01\n",
        );
        assert_eq!(parts(&input, "2026-01"), ["q 1 31 31"]);
        assert_eq!(parts(&input, "2026-02"), [""; 0]);
        let segments = segments(&input.accounts.by_id["a"], &input.catalog);
        assert!(segments[0].contains(testing::date("2026-01-31")));
        assert!(!segments[0].contains(testing::date("2026-02-01")));
    }

    #[test]
    fn an_event_with_a_problem_is_skipped() {
        let accounts = "account id=a name=A region=ON\n\
                        change account=a on=2026-01-01 seats=2\n\
                        subscribe account=a on=2026-01-02 plan=p\n\
                        subscribe account=a on=2026-01-03 plan=q\n\
                        cancel account=a on=2026-01-04\n\
                        cancel account=a on=2026-01-05\n\
                        redeem account=a on=2026-01-06 coupon=c\n\
                        redeem account=a on=2026-01-07 coupon=c\n";
        let problems = load::from_texts(CATALOG, accounts, &[]).unwrap_err();
        let shown: Vec<String> = problems.iter().map(ToString::to_string).collect();
        let expected = [
            "accounts.txt:2: not subscribed",
            "accounts.txt:4: already subscribed",
            "accounts.txt:6: not subscribed",
            "accounts.txt:8: coupon already redeemed: c",
        ];
        assert_eq!(shown, expected);
    }
}
