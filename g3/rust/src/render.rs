//! Invoices, explanations, journals and summaries as text.

use crate::account::Account;
use crate::calendar::Period;
use crate::invoice::Invoice;
use crate::journal::postings;
use crate::line::{Line, LineKind, UsageLine};
use crate::load::Loaded;
use crate::money::Money;
use crate::pricing::Working;
use crate::table::{Align, Cell, Table, align, left, right};

/// The line between two invoices or two letters.
const SEPARATOR: &str = "---\n";

/// What `check` prints.
pub fn counts(loaded: &Loaded) -> String {
    let input = &loaded.input;
    let counts = [
        ("meters", input.catalog.meters.len()),
        ("plans", input.catalog.plans.len()),
        ("charges", input.catalog.charges.len()),
        ("coupons", input.catalog.coupons.len()),
        ("taxes", input.catalog.taxes.len()),
        ("accounts", input.accounts.by_id.len()),
        ("alerts", input.accounts.alerts.len()),
        ("events", input.event_count()),
        ("files", loaded.usage_files),
        ("records", loaded.usage_records),
        ("repeats", input.usage.repeats),
    ];
    let lines = counts.map(|(name, count)| format!("{name} {count}\n"));
    format!("ok\n{}", lines.concat())
}

/// What `bill` prints: the sums over the invoices of a month.
pub fn summary<'a>(period: Period, invoices: &[Invoice<'a>], unrated: usize) -> String {
    let sum = |amount: fn(&Invoice<'a>) -> Money| -> Money { invoices.iter().map(amount).sum() };
    format!(
        "period {period}\n\
         invoices {}\n\
         subtotal {}\n\
         discounts {}\n\
         tax {}\n\
         total {}\n\
         credit {}\n\
         due {}\n\
         unrated {unrated}\n",
        invoices.len(),
        sum(Invoice::subtotal),
        sum(Invoice::discount),
        sum(Invoice::tax_amount),
        sum(Invoice::total),
        sum(|invoice| invoice.credit),
        sum(Invoice::due),
    )
}

pub fn invoice(invoice: &Invoice) -> String {
    let Account { id, name, .. } = invoice.account;
    let period = invoice.period();
    let rows = invoice.lines.iter();
    let rows = rows.map(|line| vec![Cell::text(&line.kind), Cell::Amount(line.amount)]);
    let lines = Table::new([left("line"), right("amount")], rows.collect());
    format!(
        "INVOICE {}\n\
         account  {id} ({name})\n\
         period   {} to {}\n\
         issued   {}\n\
         payable  {}\n\
         \n\
         {}\n\
         {}",
        invoice.number,
        period.first_day(),
        period.last_day(),
        invoice.issued(),
        invoice.payable(),
        lines.to_text(),
        totals(invoice),
    )
}

fn totals(invoice: &Invoice) -> String {
    let mut rows = vec![("subtotal".to_owned(), invoice.subtotal())];
    let discounts = invoice.discounts.iter();
    rows.extend(discounts.map(|d| (format!("coupon {}", d.coupon.id), -d.amount)));
    rows.extend(
        invoice
            .tax
            .map(|due| (format!("tax {} {}", due.tax.name, due.tax.rate), due.amount)),
    );
    rows.push(("total".to_owned(), invoice.total()));
    if !invoice.credit.is_zero() {
        rows.push(("credit".to_owned(), -invoice.credit));
    }
    rows.push(("due".to_owned(), invoice.due()));
    let rows: Vec<Vec<String>> = rows
        .into_iter()
        .map(|(name, amount)| vec![name, amount.to_string()])
        .collect();
    align(&[Align::Left, Align::Right], &rows)
}

/// The contents of `invoices.txt`.
pub fn invoices(invoices: &[Invoice]) -> String {
    separated(invoices.iter().map(invoice))
}

/// Texts of whole lines with a line `---` between two of them.
pub fn separated(texts: impl Iterator<Item = String>) -> String {
    texts.collect::<Vec<_>>().join(SEPARATOR)
}

/// The contents of `journal.txt`.
pub fn journal(invoices: &[Invoice]) -> String {
    let entry = |invoice: &Invoice| {
        let postings = postings(invoice)
            .into_iter()
            .map(|posting| format!("  {posting}\n"));
        format!(
            "{} {}\n{}",
            invoice.number,
            invoice.account.id,
            postings.collect::<String>()
        )
    };
    invoices.iter().map(entry).collect()
}

/// The line above the table of `history`, and the empty line after it.
pub fn history_heading(account: &Account) -> String {
    format!("account  {} ({})\n\n", account.id, account.name)
}

/// What `explain` prints.
pub fn explanation(invoice: &Invoice) -> String {
    let mut text = format!("EXPLAIN {}\n", invoice.number);
    for (number, line) in (1..).zip(&invoice.lines) {
        let heading = format!("{number}. {}", line.kind);
        text.push_str(heading.trim_end_matches(' '));
        text.push('\n');
        for step in steps(line) {
            text.push_str(&format!("   {step}\n"));
        }
    }
    text
}

fn steps(line: &Line) -> Vec<String> {
    let amount = line.amount;
    match &line.kind {
        LineKind::Fee(part) => {
            let (fee, seats) = (part.plan.fee, part.seats);
            let (charged, month) = (part.charged_days(), part.days_in_month);
            vec![format!(
                "fee {fee} x {seats} x {charged} / {month} = {amount}"
            )]
        }
        LineKind::Usage(usage) => usage_steps(usage, amount),
        LineKind::Minimum { part, least, usage } => {
            let (minimum, charged) = (part.plan.minimum, part.charged_days());
            vec![
                format!(
                    "minimum {minimum} x {charged} / {} = {least}",
                    part.days_in_month
                ),
                format!("usage {usage}"),
                format!("short {amount}"),
            ]
        }
        LineKind::Extra { on, .. } => vec![format!("extra {on} = {amount}")],
    }
}

fn usage_steps(usage: &UsageLine, amount: Money) -> Vec<String> {
    let UsageLine {
        part,
        meter,
        included,
        rated,
        working,
    } = usage;
    let records = rated.records.iter();
    let mut steps: Vec<String> = records
        .map(|record| format!("{} {} {}", record.id, record.on, record.quantity))
        .collect();
    steps.push(format!("{} = {}", meter.aggregation, rated.quantity));
    if *included != 0 {
        let (days, month) = (part.days(), part.days_in_month);
        steps.push(format!(
            "included {included} x {days} / {month} = {}",
            rated.allowance
        ));
    }
    steps.push(format!("billable {}", rated.billable));
    match working {
        Working::Flat { units, rate } => steps.push(format!("flat {units} x {rate} = {amount}")),
        Working::Graduated(tiers) => {
            let tier_steps = tiers
                .iter()
                .map(|tier| format!("tier {}: {} x {}", tier.number, tier.units, tier.rate));
            steps.extend(tier_steps);
            steps.push(format!("graduated = {amount}"));
        }
        Working::Volume { units, rate } => {
            steps.push(format!("volume {units} x {rate} = {amount}"));
        }
        Working::Package { packages, price } => {
            steps.push(format!("package {packages} x {price} = {amount}"));
        }
    }
    steps
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::Input;
    use crate::ledger::Ledger;
    use crate::testing::{self, period};

    fn input() -> Input {
        testing::input(
            "meter id=api name=API unit=call\n\
             meter id=disk name=Disk unit=gb agg=max\n\
             plan id=p name=Pro fee=10.00 minimum=9.00\n\
             charge plan=p meter=api model=graduated tiers=10:0.1,*:0.05 included=5\n\
             charge plan=p meter=disk model=package size=10 price=1.00\n\
             coupon id=c kind=amount value=1.00\n\
             tax region=ON name=HST rate=10\n",
            "account id=a name=\"Ann Lee\" region=ON\n\
             account id=b name=B region=QC\n\
             subscribe account=a on=2026-01-01 plan=p seats=2\n\
             redeem account=a on=2026-01-01 coupon=c\n\
             credit account=a on=2026-01-01 amount=5.00\n\
             extra account=b on=2026-01-07 amount=2.00 text=\"Setup  \"\n",
            "use id=2 account=a meter=api on=2026-01-09 qty=20\n\
             use id=1 account=a meter=api on=2026-01-08 qty=5\n\
             use id=3 account=a meter=disk on=2026-01-08 qty=11\n",
        )
    }

    #[test]
    fn an_invoice_has_three_parts() {
        let input = input();
        let ledger = Ledger::replay(&input, period("2026-01"));
        let expected = "INVOICE 2026-01/0001\n\
                        account  a (Ann Lee)\n\
                        period   2026-01-01 to 2026-01-31\n\
                        issued   2026-02-01\n\
                        payable  2026-03-03\n\
                        \n\
                        line                         amount\n\
                        Pro, 2 seats, 31 of 31 days   20.00\n\
                        API: 25 call, 5 included       1.50\n\
                        Disk: 11 gb, 0 included        2.00\n\
                        Pro: minimum usage             5.50\n\
                        \n\
                        subtotal        29.00\n\
                        coupon c        -1.00\n\
                        tax HST 10.00%   2.80\n\
                        total           30.80\n\
                        credit          -5.00\n\
                        due             25.80\n\
                        ---\n\
                        INVOICE 2026-01/0002\n";
        assert!(invoices(ledger.month(period("2026-01"))).starts_with(expected));
    }

    #[test]
    fn an_explanation_has_the_steps_of_each_line() {
        let input = input();
        let ledger = Ledger::replay(&input, period("2026-01"));
        let [first, second] = ledger.month(period("2026-01")) else {
            panic!("two invoices")
        };
        let expected = "EXPLAIN 2026-01/0001\n\
                        1. Pro, 2 seats, 31 of 31 days\n\
                        \x20  fee 10.00 x 2 x 31 / 31 = 20.00\n\
                        2. API: 25 call, 5 included\n\
                        \x20  1 2026-01-08 5\n\
                        \x20  2 2026-01-09 20\n\
                        \x20  sum = 25\n\
                        \x20  included 5 x 31 / 31 = 5\n\
                        \x20  billable 20\n\
                        \x20  tier 1: 10 x 0.1\n\
                        \x20  tier 2: 10 x 0.05\n\
                        \x20  graduated = 1.50\n\
                        3. Disk: 11 gb, 0 included\n\
                        \x20  3 2026-01-08 11\n\
                        \x20  max = 11\n\
                        \x20  billable 11\n\
                        \x20  package 2 x 1.00 = 2.00\n\
                        4. Pro: minimum usage\n\
                        \x20  minimum 9.00 x 31 / 31 = 9.00\n\
                        \x20  usage 3.50\n\
                        \x20  short 5.50\n";
        assert_eq!(explanation(first), expected);
        let expected = "EXPLAIN 2026-01/0002\n1. Setup\n   extra 2026-01-07 = 2.00\n";
        assert_eq!(explanation(second), expected);
    }

    #[test]
    fn the_journal_and_the_summary_cover_all_invoices() {
        let input = input();
        let ledger = Ledger::replay(&input, period("2026-01"));
        let month = ledger.month(period("2026-01"));
        let journal = journal(month);
        assert!(journal.starts_with("2026-01/0001 a\n  debit receivable 25.80\n"));
        let second = "2026-01/0002 b\n  debit receivable 2.00\n  credit revenue-extra 2.00\n";
        assert!(journal.ends_with(second));
        let expected = "period 2026-01\ninvoices 2\nsubtotal 31.00\ndiscounts 1.00\ntax 2.80\n\
                        total 32.80\ncredit 5.00\ndue 27.80\nunrated 3\n";
        assert_eq!(summary(period("2026-01"), month, 3), expected);
        assert_eq!(invoices(&[]), "");
    }
}
