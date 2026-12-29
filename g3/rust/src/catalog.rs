//! The price catalog: meters, plans with their charges, coupons and taxes.

use std::collections::BTreeMap;
use std::fmt;

use crate::fields::{
    FieldSpec, Id, MAX_COUNT, Region, Tiers, Value, check_names, optional, read, read_count,
    read_optional, required,
};
use crate::money::{Money, Percent, Rate};
use crate::problem::{Entity, Mistake, insert_new};
use crate::record::{Located, Record};

const METER: &[FieldSpec] = &[
    required("id"),
    required("name"),
    required("unit"),
    optional("agg"),
];
const PLAN: &[FieldSpec] = &[
    required("id"),
    required("name"),
    required("fee"),
    optional("trial"),
    optional("minimum"),
];
const RATE_CHARGE: &[FieldSpec] = &[
    required("plan"),
    required("meter"),
    required("model"),
    required("rate"),
    optional("included"),
];
const TIER_CHARGE: &[FieldSpec] = &[
    required("plan"),
    required("meter"),
    required("model"),
    required("tiers"),
    optional("included"),
];
const PACKAGE_CHARGE: &[FieldSpec] = &[
    required("plan"),
    required("meter"),
    required("model"),
    required("size"),
    required("price"),
    optional("included"),
];
const COUPON: &[FieldSpec] = &[
    required("id"),
    required("kind"),
    required("value"),
    optional("scope"),
    optional("months"),
];
const TAX: &[FieldSpec] = &[required("region"), required("name"), required("rate")];

/// Something that usage is measured of.
#[derive(Clone, Debug)]
pub struct Meter {
    pub id: Id,
    pub name: String,
    pub unit: Id,
    pub aggregation: Aggregation,
}

/// How the usage records of a span of days make one quantity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Aggregation {
    Sum,
    Max,
    Last,
}

#[derive(Clone, Debug)]
pub struct Plan {
    pub id: Id,
    pub name: String,
    /// For one seat and a full month.
    pub fee: Money,
    pub trial_days: i64,
    /// The least a full month's usage costs, whatever the seats.
    pub minimum: Money,
}

/// What a plan asks for the usage of one meter.
#[derive(Clone, Debug)]
pub struct Charge {
    pub plan: Id,
    pub meter: Id,
    pub model: PriceModel,
    /// The units a full month has free.
    pub included: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PriceModel {
    Flat(Rate),
    Graduated(Tiers),
    Volume(Tiers),
    Package { size: i64, price: Money },
}

#[derive(Clone, Debug)]
pub struct Coupon {
    pub id: Id,
    pub reduction: Reduction,
    pub scope: Scope,
    /// How many months it counts for; `None` when it has no end.
    pub months: Option<i64>,
}

#[derive(Clone, Copy, Debug)]
pub enum Reduction {
    Percent(Percent),
    Amount(Money),
}

/// The lines of an invoice that a coupon counts for.
#[derive(Clone, Copy, Debug)]
pub enum Scope {
    All,
    Fees,
    Usage,
}

#[derive(Clone, Debug)]
pub struct Tax {
    pub region: Region,
    pub name: String,
    pub rate: Percent,
}

/// One record of `catalog.txt`.
#[derive(Clone, Debug)]
pub enum CatalogRecord {
    Meter(Meter),
    Plan(Plan),
    Charge(Charge),
    Coupon(Coupon),
    Tax(Tax),
}

#[derive(Debug, Default)]
pub struct Catalog {
    pub meters: BTreeMap<Id, Meter>,
    pub plans: BTreeMap<Id, Plan>,
    /// In the order of the file.
    pub charges: Vec<Charge>,
    pub coupons: BTreeMap<Id, Coupon>,
    pub taxes: BTreeMap<Region, Tax>,
}

/// The `model` field of a charge, which decides what other fields there are.
enum ModelName {
    Flat,
    Graduated,
    Volume,
    Package,
}

/// The `kind` field of a coupon, which decides the type of its `value`.
enum CouponKind {
    Percent,
    Amount,
}

impl fmt::Display for Aggregation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Sum => "sum",
            Self::Max => "max",
            Self::Last => "last",
        })
    }
}

impl Value for Aggregation {
    fn parse(text: &str) -> Option<Self> {
        match text {
            "sum" => Some(Self::Sum),
            "max" => Some(Self::Max),
            "last" => Some(Self::Last),
            _ => None,
        }
    }
}

impl Value for Scope {
    fn parse(text: &str) -> Option<Self> {
        match text {
            "all" => Some(Self::All),
            "fees" => Some(Self::Fees),
            "usage" => Some(Self::Usage),
            _ => None,
        }
    }
}

impl Value for ModelName {
    fn parse(text: &str) -> Option<Self> {
        match text {
            "flat" => Some(Self::Flat),
            "graduated" => Some(Self::Graduated),
            "volume" => Some(Self::Volume),
            "package" => Some(Self::Package),
            _ => None,
        }
    }
}

impl Value for CouponKind {
    fn parse(text: &str) -> Option<Self> {
        match text {
            "percent" => Some(Self::Percent),
            "amount" => Some(Self::Amount),
            _ => None,
        }
    }
}

impl CatalogRecord {
    /// Checks a record of `catalog.txt` on its own.
    pub fn read(record: &Record) -> Result<Self, Mistake> {
        match record.kind {
            "meter" => Meter::read(record).map(Self::Meter),
            "plan" => Plan::read(record).map(Self::Plan),
            "charge" => Charge::read(record).map(Self::Charge),
            "coupon" => Coupon::read(record).map(Self::Coupon),
            "tax" => Tax::read(record).map(Self::Tax),
            kind => Err(Mistake::UnknownKind {
                kind: kind.to_owned(),
            }),
        }
    }
}

impl Meter {
    fn read(record: &Record) -> Result<Self, Mistake> {
        check_names(record, METER)?;
        Ok(Self {
            id: read(record, "id")?,
            name: read(record, "name")?,
            unit: read(record, "unit")?,
            aggregation: read_optional(record, "agg")?.unwrap_or(Aggregation::Sum),
        })
    }
}

impl Plan {
    fn read(record: &Record) -> Result<Self, Mistake> {
        check_names(record, PLAN)?;
        Ok(Self {
            id: read(record, "id")?,
            name: read(record, "name")?,
            fee: read(record, "fee")?,
            trial_days: read_count(record, "trial", 0..=365)?.unwrap_or(0),
            minimum: read_optional(record, "minimum")?.unwrap_or(Money::ZERO),
        })
    }
}

impl Charge {
    fn read(record: &Record) -> Result<Self, Mistake> {
        let model: ModelName = read(record, "model")?;
        let specs = match model {
            ModelName::Flat => RATE_CHARGE,
            ModelName::Graduated | ModelName::Volume => TIER_CHARGE,
            ModelName::Package => PACKAGE_CHARGE,
        };
        check_names(record, specs)?;
        Ok(Self {
            plan: read(record, "plan")?,
            meter: read(record, "meter")?,
            model: match model {
                ModelName::Flat => PriceModel::Flat(read(record, "rate")?),
                ModelName::Graduated => PriceModel::Graduated(read(record, "tiers")?),
                ModelName::Volume => PriceModel::Volume(read(record, "tiers")?),
                ModelName::Package => PriceModel::Package {
                    size: read_count(record, "size", 1..=MAX_COUNT)?
                        .ok_or(Mistake::MissingField { name: "size" })?,
                    price: read(record, "price")?,
                },
            },
            included: read_optional(record, "included")?.unwrap_or(0),
        })
    }

    pub fn key(&self) -> String {
        format!("{}/{}", self.plan, self.meter)
    }
}

impl Coupon {
    fn read(record: &Record) -> Result<Self, Mistake> {
        check_names(record, COUPON)?;
        Ok(Self {
            id: read(record, "id")?,
            reduction: match read(record, "kind")? {
                CouponKind::Percent => Reduction::Percent(read(record, "value")?),
                CouponKind::Amount => Reduction::Amount(read(record, "value")?),
            },
            scope: read_optional(record, "scope")?.unwrap_or(Scope::All),
            months: read_count(record, "months", 1..=120)?,
        })
    }
}

impl Tax {
    fn read(record: &Record) -> Result<Self, Mistake> {
        check_names(record, TAX)?;
        Ok(Self {
            region: read(record, "region")?,
            name: read(record, "name")?,
            rate: read(record, "rate")?,
        })
    }
}

impl Catalog {
    /// Puts the records together. The mistakes are keys used twice and references to nothing, each
    /// with its line.
    pub fn build(records: Vec<Located<CatalogRecord>>) -> (Self, Vec<Located<Mistake>>) {
        let mut catalog = Self::default();
        let mut charges = Vec::new();
        let mut charge_keys = BTreeMap::new();
        let mut mistakes = Vec::new();
        for Located { line, value } in records {
            let added = match value {
                CatalogRecord::Meter(meter) => {
                    insert_new(&mut catalog.meters, Entity::Meter, meter.id.clone(), meter)
                }
                CatalogRecord::Plan(plan) => {
                    insert_new(&mut catalog.plans, Entity::Plan, plan.id.clone(), plan)
                }
                CatalogRecord::Coupon(coupon) => insert_new(
                    &mut catalog.coupons,
                    Entity::Coupon,
                    coupon.id.clone(),
                    coupon,
                ),
                CatalogRecord::Tax(tax) => {
                    insert_new(&mut catalog.taxes, Entity::Tax, tax.region.clone(), tax)
                }
                CatalogRecord::Charge(charge) => {
                    insert_new(&mut charge_keys, Entity::Charge, charge.key(), ()).map(|()| {
                        charges.push(Located {
                            line,
                            value: charge,
                        })
                    })
                }
            };
            mistakes.extend(added.err().map(|value| Located { line, value }));
        }
        // A charge may stand before its plan and its meter, so it is checked after all records.
        for Located {
            line,
            value: charge,
        } in charges
        {
            let known = catalog
                .check_plan(&charge.plan)
                .and_then(|()| catalog.check_meter(&charge.meter));
            mistakes.extend(known.err().map(|value| Located { line, value }));
            catalog.charges.push(charge);
        }
        (catalog, mistakes)
    }

    pub fn check_plan(&self, id: &Id) -> Result<(), Mistake> {
        check_known(&self.plans, Entity::Plan, id)
    }

    pub fn check_meter(&self, id: &Id) -> Result<(), Mistake> {
        check_known(&self.meters, Entity::Meter, id)
    }

    pub fn check_coupon(&self, id: &Id) -> Result<(), Mistake> {
        check_known(&self.coupons, Entity::Coupon, id)
    }

    /// The charges of a plan, in the order of the file.
    pub fn charges_of(&self, plan: &Plan) -> impl Iterator<Item = &Charge> {
        self.charges
            .iter()
            .filter(move |charge| charge.plan == plan.id)
    }
}

/// Checks that an id that is referred to is defined.
pub fn check_known<T>(map: &BTreeMap<Id, T>, entity: Entity, id: &Id) -> Result<(), Mistake> {
    if map.contains_key(id) {
        Ok(())
    } else {
        Err(Mistake::NoSuch {
            entity,
            id: id.to_string(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::problem::InputFile;
    use crate::record::parse_file;
    use crate::testing::record;

    fn mistake(line: &str) -> String {
        record(line, CatalogRecord::read).unwrap_err().to_string()
    }

    #[test]
    fn optional_fields_have_defaults() {
        let plan = record("plan id=a name=A fee=1.00", Plan::read).unwrap();
        assert_eq!((plan.trial_days, plan.minimum), (0, Money::ZERO));
        let coupon = record("coupon id=a kind=amount value=1.00", Coupon::read).unwrap();
        assert!(matches!(coupon.scope, Scope::All));
        assert_eq!(coupon.months, None);
    }

    #[test]
    fn the_model_of_a_charge_is_checked_first() {
        assert_eq!(mistake("charge colour=red"), "missing field: model");
        assert_eq!(mistake("charge colour=red model=x"), "bad model: \"x\"");
        assert_eq!(
            mistake("charge model=flat tiers=*:1"),
            "unknown field: tiers"
        );
        assert_eq!(
            mistake("charge plan=A model=package size=1"),
            "missing field: meter"
        );
        let zero = "charge plan=a meter=b model=package size=0 price=x";
        assert_eq!(mistake(zero), "bad size: \"0\"");
    }

    #[test]
    fn the_kind_of_a_coupon_decides_its_value() {
        assert_eq!(
            mistake("coupon id=a kind=percent value=101"),
            "bad value: \"101\""
        );
        assert_eq!(
            mistake("coupon id=a kind=amount value=50"),
            "bad value: \"50\""
        );
        assert_eq!(
            mistake("coupon id=a kind=half value=x"),
            "bad kind: \"half\""
        );
    }

    #[test]
    fn a_line_has_its_duplicate_before_its_references() {
        let text = "charge plan=p meter=m model=flat rate=1\n\
                    charge plan=p meter=m model=flat rate=2\n\
                    charge plan=q meter=m model=flat rate=2\n\
                    plan id=p name=P fee=1.00\n";
        let parsed = parse_file(InputFile::Catalog, text, CatalogRecord::read);
        let (_, mistakes) = Catalog::build(parsed.records);
        let mut shown: Vec<String> = mistakes
            .iter()
            .map(|m| format!("{} {}", m.line, m.value))
            .collect();
        shown.sort();
        assert_eq!(
            shown,
            [
                "1 no such meter: m",
                "2 duplicate charge: p/m",
                "3 no such plan: q"
            ]
        );
    }
}
