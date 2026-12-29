//! The command line as a typed command.

use std::fmt;

use crate::calendar::Period;
use crate::digits;
use crate::filter::{Filter, FilterError};
use crate::report::ReportKind;

const DEFAULT_JOBS: usize = 4;
const MAX_JOBS: usize = 64;

#[derive(Debug, PartialEq, Eq)]
pub struct Options {
    pub command: Command,
    pub dir: String,
    /// How many usage files are read at once.
    pub jobs: usize,
    /// How a table is printed.
    pub format: Format,
    pub verbose: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    Check,
    Bill { period: Period },
    Invoice { period: Period, account: String },
    Explain { period: Period, account: String },
    Compare { period: Period, account: String },
    Find { period: Period, filter: Filter },
    Report { period: Period, kind: ReportKind },
    History { period: Period, account: String },
    Remind { period: Period },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Format {
    #[default]
    Text,
    Csv,
    Json,
}

/// What is wrong with a command line.
#[derive(Debug, PartialEq, Eq)]
pub enum UsageError {
    UnknownOption(String),
    BadJobs,
    BadFormat,
    NoCommand,
    UnknownCommand(String),
    FormatNotTaken {
        command: String,
    },
    WrongArgumentCount {
        command: String,
        needed: usize,
        got: usize,
    },
    NotAPeriod(String),
    UnknownReport(String),
    BadFilter(FilterError),
}

impl fmt::Display for UsageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownOption(word) => write!(f, "unknown option: {word}"),
            Self::BadJobs => write!(f, "--jobs needs a whole number from 1 to {MAX_JOBS}"),
            Self::BadFormat => f.write_str("--format needs text, csv or json"),
            Self::NoCommand => f.write_str("no command"),
            Self::UnknownCommand(word) => write!(f, "unknown command: {word}"),
            Self::FormatNotTaken { command } => write!(f, "--format does not go with {command}"),
            Self::WrongArgumentCount {
                command,
                needed,
                got,
            } => {
                write!(f, "{command} needs {needed} arguments, got {got}")
            }
            Self::NotAPeriod(word) => write!(f, "not a period: {word}"),
            Self::UnknownReport(word) => write!(f, "unknown report: {word}"),
            Self::BadFilter(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for UsageError {}

impl From<FilterError> for UsageError {
    fn from(error: FilterError) -> Self {
        Self::BadFilter(error)
    }
}

/// The first argument, before the ones after it are read.
#[derive(Clone, Copy)]
enum CommandName {
    Check,
    Bill,
    Invoice,
    Explain,
    Compare,
    Find,
    Report,
    History,
    Remind,
}

impl CommandName {
    fn parse(word: &str) -> Option<Self> {
        match word {
            "check" => Some(Self::Check),
            "bill" => Some(Self::Bill),
            "invoice" => Some(Self::Invoice),
            "explain" => Some(Self::Explain),
            "compare" => Some(Self::Compare),
            "find" => Some(Self::Find),
            "report" => Some(Self::Report),
            "history" => Some(Self::History),
            "remind" => Some(Self::Remind),
            _ => None,
        }
    }

    fn takes_format(self) -> bool {
        matches!(
            self,
            Self::Compare | Self::Find | Self::Report | Self::History
        )
    }

    /// How many arguments follow the command, the directory included.
    fn argument_count(self) -> usize {
        match self {
            Self::Check => 1,
            Self::Bill | Self::Remind => 2,
            Self::Invoice
            | Self::Explain
            | Self::Compare
            | Self::Find
            | Self::Report
            | Self::History => 3,
        }
    }

    /// Reads the arguments after the directory, of which there is the right number.
    fn with_arguments(self, period: &str, last: &str) -> Result<Command, UsageError> {
        let period =
            || Period::parse(period).ok_or_else(|| UsageError::NotAPeriod(period.to_owned()));
        let account = last.to_owned();
        Ok(match self {
            Self::Check => Command::Check,
            Self::Bill => Command::Bill { period: period()? },
            Self::Invoice => Command::Invoice {
                period: period()?,
                account,
            },
            Self::Explain => Command::Explain {
                period: period()?,
                account,
            },
            Self::Compare => Command::Compare {
                period: period()?,
                account,
            },
            Self::Find => Command::Find {
                period: period()?,
                filter: Filter::parse(last)?,
            },
            Self::Report => {
                let period = period()?;
                let kind = ReportKind::parse(last);
                let kind = kind.ok_or_else(|| UsageError::UnknownReport(last.to_owned()))?;
                Command::Report { period, kind }
            }
            Self::History => Command::History {
                period: period()?,
                account,
            },
            Self::Remind => Command::Remind { period: period()? },
        })
    }
}

impl Format {
    fn parse(word: &str) -> Option<Self> {
        match word {
            "text" => Some(Self::Text),
            "csv" => Some(Self::Csv),
            "json" => Some(Self::Json),
            _ => None,
        }
    }
}

fn parse_jobs(word: &str) -> Option<usize> {
    let jobs = usize::try_from(digits::whole(word, 9)?).ok()?;
    (1..=MAX_JOBS).contains(&jobs).then_some(jobs)
}

/// The arguments with the options taken out of them. An option without its value has `None`.
#[derive(Default)]
struct SplitArguments {
    words: Vec<String>,
    jobs: Vec<Option<String>>,
    formats: Vec<Option<String>>,
    verbose: bool,
}

impl SplitArguments {
    fn split(args: Vec<String>) -> Result<Self, UsageError> {
        let mut split = Self::default();
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--jobs" => split.jobs.push(args.next()),
                "--format" => split.formats.push(args.next()),
                "--verbose" => split.verbose = true,
                option if option.starts_with("--") => return Err(UsageError::UnknownOption(arg)),
                _ => split.words.push(arg),
            }
        }
        Ok(split)
    }
}

/// Reads every value an option was given, and gives the last, or `None` without any.
fn last_value<T>(values: &[Option<String>], parse: fn(&str) -> Option<T>) -> Option<Option<T>> {
    values
        .iter()
        .try_fold(None, |_, value| parse(value.as_deref()?).map(Some))
}

impl Options {
    /// Reads the arguments after the name of the program.
    pub fn parse(args: Vec<String>) -> Result<Self, UsageError> {
        let args = SplitArguments::split(args)?;
        let jobs = last_value(&args.jobs, parse_jobs).ok_or(UsageError::BadJobs)?;
        let format = last_value(&args.formats, Format::parse).ok_or(UsageError::BadFormat)?;

        let (word, arguments) = args.words.split_first().ok_or(UsageError::NoCommand)?;
        let name =
            CommandName::parse(word).ok_or_else(|| UsageError::UnknownCommand(word.clone()))?;
        if format.is_some() && !name.takes_format() {
            return Err(UsageError::FormatNotTaken {
                command: word.clone(),
            });
        }
        let (needed, got) = (name.argument_count(), arguments.len());
        if needed != got {
            return Err(UsageError::WrongArgumentCount {
                command: word.clone(),
                needed,
                got,
            });
        }
        let argument = |at: usize| arguments.get(at).map_or("", String::as_str);
        Ok(Self {
            command: name.with_arguments(argument(1), argument(2))?,
            dir: argument(0).to_owned(),
            jobs: jobs.unwrap_or(DEFAULT_JOBS),
            format: format.unwrap_or_default(),
            verbose: args.verbose,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::period;

    /// Parses arguments that are written with spaces between them.
    fn parse(line: &str) -> Result<Options, UsageError> {
        Options::parse(line.split_whitespace().map(str::to_owned).collect())
    }

    fn mistake(line: &str) -> String {
        parse(line).unwrap_err().to_string()
    }

    #[test]
    fn options_may_stand_anywhere_and_the_last_counts() {
        let options = parse("--jobs 9 history --format csv d 2026-01 --jobs 007 a --verbose");
        let expected = Options {
            command: Command::History {
                period: period("2026-01"),
                account: "a".to_owned(),
            },
            dir: "d".to_owned(),
            jobs: 7,
            format: Format::Csv,
            verbose: true,
        };
        assert_eq!(options, Ok(expected));
        let options = parse("check d").unwrap();
        assert_eq!(
            (options.jobs, options.format, options.verbose),
            (4, Format::Text, false)
        );
    }

    #[test]
    fn unknown_options_come_before_bad_values() {
        assert_eq!(mistake("--jobs 0 --quiet"), "unknown option: --quiet");
        assert_eq!(mistake("--"), "unknown option: --");
        let jobs = "--jobs needs a whole number from 1 to 64";
        for line in [
            "--jobs",
            "--jobs 0 --jobs 1",
            "--jobs 65",
            "--jobs --verbose",
            "--jobs +1",
        ] {
            assert_eq!(mistake(line), jobs, "{line}");
        }
        assert_eq!(mistake("--format x --jobs x"), jobs);
        assert_eq!(
            mistake("check --format"),
            "--format needs text, csv or json"
        );
    }

    #[test]
    fn mistakes_come_in_the_order_of_the_checks() {
        for (line, expected) in [
            ("--verbose", "no command"),
            ("Check --format csv", "unknown command: Check"),
            ("check --format text", "--format does not go with check"),
            ("check", "check needs 1 arguments, got 0"),
            ("report d 2026-13", "report needs 3 arguments, got 2"),
            ("report d 2026-13 x", "not a period: 2026-13"),
            ("report d 2026-01 x", "unknown report: x"),
            (
                "find d 2026-01 due",
                "bad filter at 4: expected an operator",
            ),
        ] {
            assert_eq!(mistake(line), expected, "{line}");
        }
    }
}
