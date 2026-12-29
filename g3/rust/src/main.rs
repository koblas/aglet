//! `tariff`: invoices, journals and reports from a price catalog, accounts and metered usage.

use std::process::ExitCode;

fn main() -> ExitCode {
    let args = std::env::args_os()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    tariff::app::run(args)
}
