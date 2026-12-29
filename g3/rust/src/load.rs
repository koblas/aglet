//! Loading the input in three stages: each line alone, then keys and references, then the order of
//! each account's events. A stage runs only when the ones before it found nothing.

use std::sync::atomic::{AtomicUsize, Ordering};

use crate::account::{AccountRecord, Accounts};
use crate::catalog::{Catalog, CatalogRecord};
use crate::input::Input;
use crate::problem::{self, InputFile, Mistake, Problem};
use crate::record::{Located, ParsedFile, parse_file};
use crate::source::{Source, SourceError};
use crate::timeline;
use crate::usage::{Usage, UsageRecord};

#[derive(Debug)]
pub enum LoadError {
    Source(SourceError),
    /// In the order they are printed in. There is at least one.
    Problems(Vec<Problem>),
}

impl From<SourceError> for LoadError {
    fn from(error: SourceError) -> Self {
        Self::Source(error)
    }
}

impl From<Vec<Problem>> for LoadError {
    fn from(problems: Vec<Problem>) -> Self {
        Self::Problems(problems)
    }
}

/// An input that is right, and how much usage was read for it.
#[derive(Debug)]
pub struct Loaded {
    pub input: Input,
    pub usage_files: usize,
    /// Repeats included.
    pub usage_records: usize,
}

/// What the workers that read usage files count together.
#[derive(Debug, Default)]
struct Counts {
    files: AtomicUsize,
    records: AtomicUsize,
    problems: AtomicUsize,
}

impl Counts {
    fn parse_usage(&self, file: &InputFile, text: &str) -> ParsedFile<UsageRecord> {
        let parsed = parse_file(file.clone(), text, UsageRecord::read);
        self.files.fetch_add(1, Ordering::Relaxed);
        self.records
            .fetch_add(parsed.records.len(), Ordering::Relaxed);
        self.problems
            .fetch_add(parsed.problems.len(), Ordering::Relaxed);
        parsed
    }
}

/// Reads and checks the whole input, with up to `jobs` usage files at once.
pub fn load(source: &Source, jobs: usize) -> Result<Loaded, LoadError> {
    let catalog = source.read(&InputFile::Catalog)?;
    let accounts = source.read(&InputFile::Accounts)?;
    let counts = Counts::default();
    let usage = source.read_all(&source.usage_files()?, jobs, |file, text| {
        counts.parse_usage(file, text)
    })?;
    Ok(assemble(&catalog, &accounts, usage, counts)?)
}

/// Loads an input from the texts of its files. The usage files are in read order.
#[cfg(test)]
pub fn from_texts(
    catalog: &str,
    accounts: &str,
    usage: &[(&str, &str)],
) -> Result<Loaded, Vec<Problem>> {
    let counts = Counts::default();
    let usage = usage
        .iter()
        .map(|(name, text)| counts.parse_usage(&InputFile::Usage((*name).to_owned()), text))
        .collect();
    assemble(catalog, accounts, usage, counts)
}

fn assemble(
    catalog: &str,
    accounts: &str,
    mut usage: Vec<ParsedFile<UsageRecord>>,
    counts: Counts,
) -> Result<Loaded, Vec<Problem>> {
    // Stage 1.
    let mut catalog = parse_file(InputFile::Catalog, catalog, CatalogRecord::read);
    let mut accounts = parse_file(InputFile::Accounts, accounts, AccountRecord::read);
    let mut problems = Vec::new();
    for file in &mut usage {
        problems.append(&mut file.problems);
    }
    let counted = counts.problems.into_inner();
    assert_eq!(
        counted,
        problems.len(),
        "the workers count every problem in the usage files"
    );
    problems.append(&mut catalog.problems);
    problems.append(&mut accounts.problems);
    stop_at_any(problems)?;

    // Stage 2.
    let (catalog, catalog_mistakes) = Catalog::build(catalog.records);
    let (accounts, account_mistakes) = Accounts::build(accounts.records, &catalog);
    let (usage, mut problems) = Usage::build(usage, &catalog, &accounts);
    problems.extend(in_file(&InputFile::Catalog, catalog_mistakes));
    problems.extend(in_file(&InputFile::Accounts, account_mistakes));
    stop_at_any(problems)?;

    // Stage 3.
    let mistakes = accounts
        .by_id
        .values()
        .flat_map(|a| timeline::check(a, &catalog))
        .collect();
    stop_at_any(in_file(&InputFile::Accounts, mistakes).collect())?;

    Ok(Loaded {
        input: Input {
            catalog,
            accounts,
            usage,
        },
        usage_files: counts.files.into_inner(),
        usage_records: counts.records.into_inner(),
    })
}

fn in_file(file: &InputFile, mistakes: Vec<Located<Mistake>>) -> impl Iterator<Item = Problem> {
    let problem = |Located { line, value }| Problem {
        file: file.clone(),
        line,
        mistake: value,
    };
    mistakes.into_iter().map(problem)
}

fn stop_at_any(mut problems: Vec<Problem>) -> Result<(), Vec<Problem>> {
    if problems.is_empty() {
        return Ok(());
    }
    problem::sort(&mut problems);
    Err(problems)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CATALOG: &str = "meter id=api name=API unit=call\nplan id=p name=P fee=1.00\n";
    const ACCOUNTS: &str = "account id=a name=A region=ON\n";

    fn problems(catalog: &str, accounts: &str, usage: &[(&str, &str)]) -> Vec<String> {
        let found = from_texts(catalog, accounts, usage).unwrap_err();
        found.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn repeats_are_among_the_records() {
        let line = "use id=1 account=a meter=api on=2026-01-01 qty=1\n";
        let loaded = from_texts(CATALOG, ACCOUNTS, &[("a.txt", line), ("b.txt", line)]).unwrap();
        assert_eq!((loaded.usage_files, loaded.usage_records), (2, 2));
        assert_eq!(loaded.input.usage.repeats, 1);
    }

    #[test]
    fn problems_of_all_files_come_in_order() {
        let found = problems("x", "x\ny", &[("a.txt", "x"), ("b.txt", "x")]);
        let expected = [
            "catalog.txt:1: unknown record kind: x",
            "accounts.txt:1: unknown record kind: x",
            "accounts.txt:2: unknown record kind: y",
            "usage/a.txt:1: unknown record kind: x",
            "usage/b.txt:1: unknown record kind: x",
        ];
        assert_eq!(found, expected);
    }

    #[test]
    fn a_stage_runs_only_when_the_ones_before_found_nothing() {
        let cancel = "cancel account=a on=2026-01-01\n";
        let unknown = "cancel account=b on=2026-01-01\n";
        let stage_3 = format!("{ACCOUNTS}{cancel}");
        assert_eq!(
            problems(CATALOG, &stage_3, &[]),
            ["accounts.txt:2: not subscribed"]
        );
        let stage_2 = format!("{stage_3}{unknown}");
        assert_eq!(
            problems(CATALOG, &stage_2, &[]),
            ["accounts.txt:3: no such account: b"]
        );
        let stage_1 = format!("{stage_2}x\n");
        assert_eq!(
            problems(CATALOG, &stage_1, &[]),
            ["accounts.txt:4: unknown record kind: x"]
        );
    }
}
