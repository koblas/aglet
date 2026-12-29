//! What a quantity costs by a price model, and how that came about.

use crate::catalog::PriceModel;
use crate::fields::TierUnits;
use crate::money::{Cost, Money, Rate};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Price {
    pub amount: Money,
    pub working: Working,
}

/// How an amount was worked out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Working {
    Flat { units: i64, rate: Rate },
    Graduated(Vec<TierUnits>),
    Volume { units: i64, rate: Rate },
    Package { packages: i64, price: Money },
}

pub fn price(model: &PriceModel, units: i64) -> Price {
    match model {
        PriceModel::Flat(rate) => Price {
            amount: rate.cost_of(units).rounded(),
            working: Working::Flat { units, rate: *rate },
        },
        PriceModel::Graduated(tiers) => {
            let filled = tiers.fill(units);
            let cost: Cost = filled.iter().map(|tier| tier.cost()).sum();
            Price {
                amount: cost.rounded(),
                working: Working::Graduated(filled),
            }
        }
        PriceModel::Volume(tiers) => {
            let rate = tiers.rate_at(units);
            Price {
                amount: rate.cost_of(units).rounded(),
                working: Working::Volume { units, rate },
            }
        }
        PriceModel::Package { size, price } => {
            let packages = units / size + i64::from(units % size > 0);
            Price {
                amount: *price * packages,
                working: Working::Package {
                    packages,
                    price: *price,
                },
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fields::{Tiers, Value};
    use crate::testing::money;

    fn tiers(text: &str) -> Tiers {
        Tiers::parse(text).unwrap()
    }

    #[test]
    fn flat_rounds_half_a_cent_up() {
        let model = PriceModel::Flat(Rate::parse("0.005").unwrap());
        assert_eq!(price(&model, 1).amount, money("0.01"));
        assert_eq!(price(&model, 0).amount, money("0.00"));
    }

    #[test]
    fn graduated_rounds_the_sum_once() {
        // Each tier alone would round 0.004 down to nothing.
        let model = PriceModel::Graduated(tiers("1:0.004,2:0.004,*:0.004"));
        assert_eq!(price(&model, 3).amount, money("0.01"));
    }

    #[test]
    fn volume_takes_all_units_at_one_rate() {
        let model = PriceModel::Volume(tiers("10:2,*:1"));
        assert_eq!(price(&model, 10).amount, money("20.00"));
        assert_eq!(price(&model, 11).amount, money("11.00"));
    }

    #[test]
    fn a_package_begun_is_paid_in_full() {
        let model = PriceModel::Package {
            size: 500,
            price: money("2.50"),
        };
        assert_eq!(price(&model, 0).amount, money("0.00"));
        assert_eq!(price(&model, 500).amount, money("2.50"));
        assert_eq!(price(&model, 501).amount, money("5.00"));
    }
}
