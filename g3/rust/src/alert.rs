//! The day an alert is reached.

use crate::account::Alert;
use crate::calendar::{Date, Period};
use crate::usage::Usage;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reached {
    pub on: Date,
    /// The sum at the end of the month.
    pub quantity: i64,
}

/// Adds up the month's usage that an alert watches, and says when it went above the limit.
pub fn reached(alert: &Alert, usage: &Usage, period: Period) -> Option<Reached> {
    let (from, to) = (period.first_day(), period.next().first_day());
    let mut quantity = 0;
    let mut on = None;
    for record in usage.between(&alert.account, &alert.meter, from, to) {
        quantity += record.quantity;
        if quantity > alert.above {
            on = on.or(Some(record.on));
        }
    }
    on.map(|on| Reached { on, quantity })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{self, date, period};

    #[test]
    fn an_alert_is_reached_above_its_limit_and_starts_again_each_month() {
        let input = testing::input(
            "meter id=m name=M unit=u agg=max\n",
            "account id=a name=A region=ON\nalert id=x account=a meter=m above=10\n",
            "use id=1 account=a meter=m on=2026-01-31 qty=10\n\
             use id=2 account=a meter=m on=2026-02-20 qty=1\n\
             use id=3 account=a meter=m on=2026-02-10 qty=10\n\
             use id=4 account=a meter=m on=2026-02-28 qty=5\n",
        );
        let alert = &input.accounts.alerts["x"];
        assert_eq!(reached(alert, &input.usage, period("2026-01")), None);
        let expected = Reached {
            on: date("2026-02-20"),
            quantity: 16,
        };
        assert_eq!(
            reached(alert, &input.usage, period("2026-02")),
            Some(expected)
        );
    }
}
