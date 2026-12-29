//! Runs a command: loads the input, works out the result, and prints or writes it.

use std::fmt;
use std::io::{self, Write};
use std::process::ExitCode;

use crate::account::Account;
use crate::calendar::Period;
use crate::compare::compare;
use crate::export::{to_csv, to_json};
use crate::find::find;
use crate::history::history;
use crate::input::Input;
use crate::invoice::Invoice;
use crate::ledger::Ledger;
use crate::load::{LoadError, Loaded, load};
use crate::options::{Command, Format, Options, UsageError};
use crate::problem::Problem;
use crate::rating::unrated;
use crate::reminder::{Letter, letters};
use crate::render;
use crate::report::report;
use crate::source::{Source, SourceError};
use crate::table::Table;

/// Why a run failed.
#[derive(Debug)]
enum AppError {
    Usage(UsageError),
    Source(SourceError),
    Problems(Vec<Problem>),
    NoSuchAccount(String),
    NoInvoice { account: String, period: Period },
    Output(io::Error),
}

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Usage(error) => error.fmt(f),
            Self::Source(error) => error.fmt(f),
            Self::Problems(problems) if problems.len() == 1 => {
                f.write_str("1 problem in the input")
            }
            Self::Problems(problems) => write!(f, "{} problems in the input", problems.len()),
            Self::NoSuchAccount(word) => write!(f, "no such account: {word}"),
            Self::NoInvoice { account, period } => {
                write!(f, "no invoice for {account} in {period}")
            }
            Self::Output(error) => write!(f, "cannot write standard output: {error}"),
        }
    }
}

impl From<UsageError> for AppError {
    fn from(error: UsageError) -> Self {
        Self::Usage(error)
    }
}

impl From<SourceError> for AppError {
    fn from(error: SourceError) -> Self {
        Self::Source(error)
    }
}

impl From<LoadError> for AppError {
    fn from(error: LoadError) -> Self {
        match error {
            LoadError::Source(error) => Self::Source(error),
            LoadError::Problems(problems) => Self::Problems(problems),
        }
    }
}

/// Runs the program with the arguments after its name.
pub fn run(args: Vec<String>) -> ExitCode {
    let printed = match execute(args) {
        Ok(output) => print(&output),
        Err(AppError::Problems(problems)) => {
            let lines: String = problems
                .iter()
                .map(|problem| format!("{problem}\n"))
                .collect();
            print(&lines).and(Err(AppError::Problems(problems)))
        }
        Err(error) => Err(error),
    };
    match printed {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            // When standard error cannot be written, the exit status still tells of the failure.
            let _ = writeln!(io::stderr(), "error: {error}");
            ExitCode::FAILURE
        }
    }
}

fn print(text: &str) -> Result<(), AppError> {
    let mut stdout = io::stdout().lock();
    stdout
        .write_all(text.as_bytes())
        .and_then(|()| stdout.flush())
        .map_err(AppError::Output)
}

/// Does all of a command but printing its output, which it gives back.
fn execute(args: Vec<String>) -> Result<String, AppError> {
    let options = Options::parse(args)?;
    let source = Source::new(&options.dir, options.verbose);
    let loaded = load(&source, options.jobs)?;
    let Loaded { input, .. } = &loaded;
    match options.command {
        Command::Check => Ok(render::counts(&loaded)),
        Command::Bill { period } => bill(&source, input, period),
        Command::Invoice { period, account } => {
            let ledger = Ledger::replay(input, period);
            Ok(render::invoice(find_invoice(
                input, &ledger, period, &account,
            )?))
        }
        Command::Explain { period, account } => {
            let ledger = Ledger::replay(input, period);
            Ok(render::explanation(find_invoice(
                input, &ledger, period, &account,
            )?))
        }
        Command::Compare { period, account } => {
            let ledger = Ledger::replay(input, period);
            let found = find_account(input, &account)?;
            let before = ledger.invoice(period.previous(), found);
            let after = ledger.invoice(period, found);
            if before.or(after).is_none() {
                return Err(AppError::NoInvoice { account, period });
            }
            Ok(show(&compare(before, after), options.format))
        }
        Command::Find { period, filter } => {
            let ledger = Ledger::replay(input, period);
            Ok(show(&find(&filter, ledger.month(period)), options.format))
        }
        Command::Report { period, kind } => {
            let ledger = Ledger::replay(input, period);
            Ok(show(&report(kind, input, &ledger, period), options.format))
        }
        Command::History { period, account } => {
            let account = find_account(input, &account)?;
            let ledger = Ledger::replay(input, period);
            let table = show(
                &history(account, &input.catalog, &ledger, period),
                options.format,
            );
            Ok(match options.format {
                Format::Text => render::history_heading(account) + &table,
                Format::Csv | Format::Json => table,
            })
        }
        Command::Remind { period } => {
            let ledger = Ledger::replay(input, period);
            let letters = letters(input, &ledger, period);
            if letters.is_empty() {
                return Ok("no reminders\n".to_owned());
            }
            Ok(render::separated(letters.iter().map(Letter::to_text)))
        }
    }
}

/// Writes the invoices and the journal of a month, and gives the summary.
fn bill(source: &Source, input: &Input, period: Period) -> Result<String, AppError> {
    let ledger = Ledger::replay(input, period);
    let invoices = ledger.month(period);
    let journal = render::journal(invoices);
    source.write(
        &format!("out/{period}/invoices.txt"),
        &render::invoices(invoices),
    )?;
    source.write(&format!("out/{period}/journal.txt"), &journal)?;
    Ok(render::summary(
        period,
        invoices,
        unrated(input, period).len(),
    ))
}

fn find_account<'a>(input: &'a Input, word: &str) -> Result<&'a Account, AppError> {
    input
        .accounts
        .by_id
        .get(word)
        .ok_or_else(|| AppError::NoSuchAccount(word.to_owned()))
}

fn find_invoice<'a>(
    input: &'a Input,
    ledger: &'a Ledger<'a>,
    period: Period,
    word: &str,
) -> Result<&'a Invoice<'a>, AppError> {
    let account = find_account(input, word)?;
    ledger
        .invoice(period, account)
        .ok_or_else(|| AppError::NoInvoice {
            account: word.to_owned(),
            period,
        })
}

fn show(table: &Table, format: Format) -> String {
    match format {
        Format::Text => table.to_text(),
        Format::Csv => to_csv(table),
        Format::Json => to_json(table),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scratch::Scratch;

    fn input(name: &str) -> Scratch {
        let dir = Scratch::new(name);
        dir.write("catalog.txt", "plan id=p name=P fee=10.00\n");
        let accounts = "account id=a name=A region=ON\n\
                        account id=b name=B region=ON\n\
                        subscribe account=a on=2026-01-01 plan=p\n\
                        cancel account=a on=2026-02-01\n";
        dir.write("accounts.txt", accounts);
        dir
    }

    fn execute_in(dir: &Scratch, command: &str, arguments: &[&str]) -> Result<String, String> {
        let dir = dir.path().to_str().unwrap();
        let args = [&[command, dir], arguments]
            .concat()
            .into_iter()
            .map(str::to_owned)
            .collect();
        execute(args).map_err(|error| error.to_string())
    }

    #[test]
    fn bill_writes_two_files_also_without_invoices() {
        let dir = input("app-bill");
        let summary = execute_in(&dir, "bill", &["2026-01"]).unwrap();
        assert!(summary.starts_with("period 2026-01\ninvoices 1\n"));
        assert!(
            dir.read("out/2026-01/invoices.txt")
                .starts_with("INVOICE 2026-01/0001\n")
        );
        let journal = "2026-01/0001 a\n  debit receivable 10.00\n  credit revenue-fees 10.00\n";
        assert_eq!(dir.read("out/2026-01/journal.txt"), journal);
        execute_in(&dir, "bill", &["2025-01"]).unwrap();
        assert_eq!(dir.read("out/2025-01/invoices.txt"), "");
        assert_eq!(dir.read("out/2025-01/journal.txt"), "");
    }

    #[test]
    fn a_directory_that_cannot_be_made_is_told_of_as_the_first_file() {
        let dir = input("app-unwritable");
        dir.write("out", "a file");
        let error = execute_in(&dir, "bill", &["2026-01"]).unwrap_err();
        assert_eq!(error, "cannot write out/2026-01/invoices.txt");
    }

    #[test]
    fn accounts_and_invoices_that_are_not_there() {
        let dir = input("app-missing");
        for command in ["invoice", "explain", "compare", "history"] {
            let error = execute_in(&dir, command, &["2026-01", "Z"]).unwrap_err();
            assert_eq!(error, "no such account: Z", "{command}");
        }
        for command in ["invoice", "explain", "compare"] {
            let error = execute_in(&dir, command, &["2026-01", "b"]).unwrap_err();
            assert_eq!(error, "no invoice for b in 2026-01", "{command}");
        }
        // The month before has an invoice, which is enough to compare.
        assert!(execute_in(&dir, "compare", &["2026-02", "a"]).is_ok());
        assert!(execute_in(&dir, "compare", &["2026-03", "a"]).is_err());
    }

    #[test]
    fn problems_are_counted() {
        let dir = input("app-problems");
        dir.write("usage/a.txt", "x\n");
        assert_eq!(
            execute_in(&dir, "check", &[]),
            Err("1 problem in the input".to_owned())
        );
        dir.write("usage/b.txt", "x\n");
        assert_eq!(
            execute_in(&dir, "check", &[]),
            Err("2 problems in the input".to_owned())
        );
    }
}
