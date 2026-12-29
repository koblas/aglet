//! The five reports over the invoices of a month.

use std::collections::{BTreeMap, BTreeSet};

use crate::aging::{Bucket, Standing};
use crate::alert;
use crate::calendar::Period;
use crate::fields::Id;
use crate::input::Input;
use crate::ledger::Ledger;
use crate::line::{LineKind, LineSums};
use crate::money::Money;
use crate::rating;
use crate::table::{Cell, Table, left, right};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReportKind {
    Revenue,
    Usage,
    Tax,
    Aging,
    Alerts,
}

impl ReportKind {
    pub fn parse(word: &str) -> Option<Self> {
        match word {
            "revenue" => Some(Self::Revenue),
            "usage" => Some(Self::Usage),
            "tax" => Some(Self::Tax),
            "aging" => Some(Self::Aging),
            "alerts" => Some(Self::Alerts),
            _ => None,
        }
    }
}

/// Makes a report from a ledger that ends at `period`.
pub fn report(kind: ReportKind, input: &Input, ledger: &Ledger, period: Period) -> Table {
    match kind {
        ReportKind::Revenue => revenue(ledger, period),
        ReportKind::Usage => usage(input, ledger, period),
        ReportKind::Tax => tax(input, ledger, period),
        ReportKind::Aging => aging(input, ledger, period),
        ReportKind::Alerts => alerts(input, period),
    }
}

fn revenue(ledger: &Ledger, period: Period) -> Table {
    #[derive(Default)]
    struct Revenue<'a> {
        accounts: BTreeSet<&'a Id>,
        sums: LineSums,
    }

    fn row(name: Cell, Revenue { accounts, sums }: &Revenue) -> Vec<Cell> {
        vec![
            name,
            Cell::len(accounts.len()),
            Cell::Amount(sums.fees),
            Cell::Amount(sums.usage),
            Cell::Amount(sums.extra),
            Cell::Amount(sums.total()),
        ]
    }

    // Extra lines have no plan, and `None` sorts before every plan.
    let mut by_plan: BTreeMap<Option<&Id>, Revenue> = BTreeMap::new();
    let mut total = Revenue::default();
    for invoice in ledger.month(period) {
        for line in &invoice.lines {
            let plan = line.kind.plan().map(|plan| &plan.id);
            for revenue in [by_plan.entry(plan).or_default(), &mut total] {
                revenue.accounts.insert(&invoice.account.id);
                revenue.sums.add(line);
            }
        }
    }
    let rows = by_plan
        .iter()
        .map(|(plan, revenue)| row(plan.map_or(Cell::Empty, Cell::text), revenue));
    let columns = [
        left("plan"),
        right("accounts"),
        right("fees"),
        right("usage"),
        right("extra"),
        right("total"),
    ];
    Table::new(columns, rows.collect()).with_total(row(Cell::text("total"), &total))
}

fn usage(input: &Input, ledger: &Ledger, period: Period) -> Table {
    #[derive(Default)]
    struct MeterUsage {
        records: i64,
        quantity: i64,
        billable: i64,
        amount: Money,
        unrated: i64,
    }

    let mut by_meter: BTreeMap<&Id, MeterUsage> = BTreeMap::new();
    for account in input.accounts.by_id.keys() {
        for record in input.usage.of_month(account, period) {
            by_meter.entry(&record.meter).or_default().records += 1;
        }
    }
    for record in rating::unrated(input, period) {
        by_meter.entry(&record.meter).or_default().unrated += 1;
    }
    for line in ledger
        .month(period)
        .iter()
        .flat_map(|invoice| &invoice.lines)
    {
        if let LineKind::Usage(usage) = &line.kind {
            let meter = by_meter.entry(&usage.meter.id).or_default();
            meter.quantity += usage.rated.quantity;
            meter.billable += usage.rated.billable;
            meter.amount += line.amount;
        }
    }
    let rows = by_meter.iter().map(|(meter, usage)| {
        vec![
            Cell::text(meter),
            Cell::Count(usage.records),
            Cell::Count(usage.quantity),
            Cell::Count(usage.billable),
            Cell::Amount(usage.amount),
            Cell::Count(usage.unrated),
        ]
    });
    let columns = [
        left("meter"),
        right("records"),
        right("quantity"),
        right("billable"),
        right("amount"),
        right("unrated"),
    ];
    Table::new(columns, rows.collect()).with_total([
        Cell::text("total"),
        Cell::Count(by_meter.values().map(|usage| usage.records).sum()),
        Cell::Empty,
        Cell::Empty,
        Cell::Amount(by_meter.values().map(|usage| usage.amount).sum()),
        Cell::Count(by_meter.values().map(|usage| usage.unrated).sum()),
    ])
}

fn tax(input: &Input, ledger: &Ledger, period: Period) -> Table {
    #[derive(Default)]
    struct RegionTax {
        taxable: Money,
        exempt: Money,
        tax: Money,
    }

    let mut by_region: BTreeMap<_, RegionTax> = BTreeMap::new();
    for invoice in ledger.month(period) {
        let region = by_region.entry(&invoice.account.region).or_default();
        if invoice.account.exempt {
            region.exempt += invoice.taxable();
        } else {
            region.taxable += invoice.taxable();
        }
        region.tax += invoice.tax_amount();
    }
    let rows = by_region.iter().map(|(region, sums)| {
        let tax = input.catalog.taxes.get(*region);
        vec![
            Cell::text(region),
            tax.map_or(Cell::Empty, |tax| Cell::text(&tax.name)),
            tax.map_or(Cell::Empty, |tax| Cell::text(tax.rate)),
            Cell::Amount(sums.taxable),
            Cell::Amount(sums.exempt),
            Cell::Amount(sums.tax),
        ]
    });
    let columns = [
        left("region"),
        left("name"),
        right("rate"),
        right("taxable"),
        right("exempt"),
        right("tax"),
    ];
    Table::new(columns, rows.collect()).with_total([
        Cell::text("total"),
        Cell::Empty,
        Cell::Empty,
        Cell::Amount(by_region.values().map(|sums| sums.taxable).sum()),
        Cell::Amount(by_region.values().map(|sums| sums.exempt).sum()),
        Cell::Amount(by_region.values().map(|sums| sums.tax).sum()),
    ])
}

fn aging(input: &Input, ledger: &Ledger, period: Period) -> Table {
    const BUCKETS: [Bucket; 5] = [
        Bucket::Current,
        Bucket::To30,
        Bucket::To60,
        Bucket::To90,
        Bucket::Over90,
    ];

    let accounts = input.accounts.by_id.values();
    let standings: Vec<(&Id, Standing)> = accounts
        .filter(|account| ledger.invoices_of(account).next().is_some())
        .map(|account| (&account.id, Standing::of(ledger, account, period)))
        .collect();
    let rows = standings.iter().map(|(account, standing)| {
        let mut row = vec![Cell::text(account)];
        row.extend(BUCKETS.map(|bucket| Cell::Amount(standing.open_in(bucket))));
        row.extend([Cell::Amount(standing.prepaid), Cell::text(standing.stage())]);
        row
    });
    let sum = |amount: &dyn Fn(&Standing) -> Money| {
        Cell::Amount(standings.iter().map(|(_, standing)| amount(standing)).sum())
    };
    let mut total = vec![Cell::text("total")];
    total.extend(BUCKETS.map(|bucket| sum(&|standing| standing.open_in(bucket))));
    total.extend([sum(&|standing| standing.prepaid), Cell::Empty]);
    let columns = [
        left("account"),
        right("current"),
        right("1-30"),
        right("31-60"),
        right("61-90"),
        right("over 90"),
        right("prepaid"),
        left("stage"),
    ];
    Table::new(columns, rows.collect()).with_total(total)
}

fn alerts(input: &Input, period: Period) -> Table {
    let rows = input.accounts.alerts.values().filter_map(|alert| {
        let reached = alert::reached(alert, &input.usage, period)?;
        Some(vec![
            Cell::text(&alert.id),
            Cell::text(&alert.account),
            Cell::text(&alert.meter),
            Cell::Count(alert.above),
            Cell::text(reached.on),
            Cell::Count(reached.quantity),
        ])
    });
    let columns = [
        left("alert"),
        left("account"),
        left("meter"),
        right("above"),
        left("reached"),
        right("quantity"),
    ];
    Table::new(columns, rows.collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{self, period};

    const CATALOG: &str = "meter id=api name=API unit=call\n\
                           meter id=disk name=Disk unit=gb\n\
                           plan id=p name=P fee=10.00 minimum=3.00\n\
                           charge plan=p meter=api model=flat rate=0.01 included=100\n\
                           tax region=ON name=HST rate=10\n";
    const ACCOUNTS: &str = "account id=a name=A region=ON terms=0\n\
                            account id=b name=B region=ON exempt=yes\n\
                            account id=c name=C region=QC\n\
                            subscribe account=a on=2026-01-01 plan=p\n\
                            subscribe account=b on=2026-01-01 plan=p\n\
                            extra account=b on=2026-01-01 amount=1.00 text=x\n\
                            extra account=c on=2026-01-01 amount=2.00 text=x\n\
                            payment account=c on=2026-01-01 amount=5.00\n\
                            alert id=y account=a meter=api above=100\n\
                            alert id=x account=a meter=disk above=0\n";
    const USAGE: &str = "use id=1 account=a meter=api on=2026-01-09 qty=300\n\
                         use id=2 account=a meter=disk on=2026-01-09 qty=7\n\
                         use id=3 account=c meter=api on=2026-01-09 qty=9\n";

    fn text(kind: ReportKind, month: &str) -> String {
        let input = testing::input(CATALOG, ACCOUNTS, USAGE);
        let ledger = Ledger::replay(&input, period(month));
        report(kind, &input, &ledger, period(month)).to_text()
    }

    #[test]
    fn revenue_has_extra_lines_before_the_plans() {
        let expected = "plan   accounts   fees  usage  extra  total\n\
                        -             2   0.00   0.00   3.00   3.00\n\
                        p             2  20.00   6.00   0.00  26.00\n\
                        total         3  20.00   6.00   3.00  29.00\n";
        assert_eq!(text(ReportKind::Revenue, "2026-01"), expected);
    }

    #[test]
    fn usage_counts_records_that_are_not_charged() {
        let expected = "meter  records  quantity  billable  amount  unrated\n\
                        api          2       300       200    2.00        1\n\
                        disk         1         0         0    0.00        1\n\
                        total        3         -         -    2.00        2\n";
        assert_eq!(text(ReportKind::Usage, "2026-01"), expected);
    }

    #[test]
    fn tax_keeps_exempt_amounts_apart() {
        let expected = "region  name    rate  taxable  exempt   tax\n\
                        ON      HST   10.00%    13.00   14.00  1.30\n\
                        QC      -          -     2.00    0.00  0.00\n\
                        total   -          -    15.00   14.00  1.30\n";
        assert_eq!(text(ReportKind::Tax, "2026-01"), expected);
    }

    #[test]
    fn aging_has_every_account_that_was_ever_invoiced() {
        let expected = "account  current   1-30  31-60  61-90  over 90  prepaid  stage\n\
             a          14.30  14.30   0.00   0.00     0.00     0.00  warning\n\
             b          27.00   0.00   0.00   0.00     0.00     0.00  ok\n\
             c           0.00   0.00   0.00   0.00     0.00     3.00  ok\n\
             total      41.30  14.30   0.00   0.00     0.00     3.00  -\n";
        assert_eq!(text(ReportKind::Aging, "2026-02"), expected);
    }

    #[test]
    fn alerts_have_no_total() {
        let expected = "alert  account  meter  above  reached     quantity\n\
                        x      a        disk       0  2026-01-09         7\n\
                        y      a        api      100  2026-01-09       300\n";
        assert_eq!(text(ReportKind::Alerts, "2026-01"), expected);
        assert_eq!(text(ReportKind::Alerts, "2026-02").lines().count(), 1);
    }
}
