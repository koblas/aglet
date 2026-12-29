//! What an account's redeemed coupons take off an invoice.

use crate::account::{Account, EventKind};
use crate::calendar::Period;
use crate::catalog::{Catalog, Coupon, Reduction, Scope};
use crate::line::LineSums;
use crate::money::Money;

#[derive(Clone, Copy, Debug)]
pub struct Discount<'a> {
    pub coupon: &'a Coupon,
    /// Above zero.
    pub amount: Money,
}

/// The discounts of a month whose lines come to `sums`, in the order the coupons were redeemed.
pub fn discounts<'a>(
    account: &Account,
    catalog: &'a Catalog,
    period: Period,
    sums: &LineSums,
) -> Vec<Discount<'a>> {
    let mut left = sums.total();
    let mut discounts = Vec::new();
    for event in &account.events {
        let EventKind::Redeem { coupon } = &event.kind else {
            continue;
        };
        let coupon = &catalog.coupons[coupon];
        if !counts(coupon, event.on.period(), period) {
            continue;
        }
        let in_scope = match coupon.scope {
            Scope::All => sums.total(),
            Scope::Fees => sums.fees,
            Scope::Usage => sums.usage,
        };
        let base = in_scope.min(left);
        let amount = match coupon.reduction {
            Reduction::Percent(percent) => percent.of(base),
            Reduction::Amount(amount) => amount.min(base),
        };
        if !amount.is_zero() {
            left -= amount;
            discounts.push(Discount { coupon, amount });
        }
    }
    discounts
}

fn counts(coupon: &Coupon, redeemed: Period, period: Period) -> bool {
    let since = period.months_since(redeemed);
    since >= 0 && coupon.months.is_none_or(|months| since < months)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{self, money, period};

    const CATALOG: &str = "coupon id=half kind=percent value=50 scope=usage\n\
                           coupon id=big kind=amount value=70.00 months=2\n\
                           coupon id=fees kind=percent value=100 scope=fees\n";

    fn shown(events: &str, month: &str) -> Vec<String> {
        let accounts = format!("account id=a name=A region=ON\n{events}");
        let input = testing::input(CATALOG, &accounts, "");
        let sums = LineSums {
            fees: money("40.00"),
            usage: money("30.01"),
            extra: money("10.00"),
        };
        discounts(
            &input.accounts.by_id["a"],
            &input.catalog,
            period(month),
            &sums,
        )
        .iter()
        .map(|discount| format!("{} {}", discount.coupon.id, discount.amount))
        .collect()
    }

    #[test]
    fn a_coupon_takes_no_more_than_the_others_left() {
        let events = "redeem account=a on=2026-01-31 coupon=half\n\
                      redeem account=a on=2026-01-31 coupon=fees\n\
                      redeem account=a on=2026-01-01 coupon=big\n";
        // 80.01 less 70.00 leaves 10.01, of which half is 5.005.
        assert_eq!(
            shown(events, "2026-01"),
            ["big 70.00", "half 5.01", "fees 5.00"]
        );
        assert_eq!(shown(events, "2026-03"), ["half 15.01", "fees 40.00"]);
    }

    #[test]
    fn a_coupon_counts_from_the_month_it_is_redeemed_in() {
        let events = "redeem account=a on=2026-02-28 coupon=big\n";
        assert_eq!(shown(events, "2026-01"), [""; 0]);
        assert_eq!(shown(events, "2026-02"), ["big 70.00"]);
        assert_eq!(shown(events, "2026-03"), ["big 70.00"]);
        assert_eq!(shown(events, "2026-04"), [""; 0]);
    }
}
