//! A usage billing engine. It keeps no state: every run replays the months before the one asked
//! for.
//!
//! The way through the modules is: `options` reads the command line, `source` and `load` the input,
//! `ledger` replays the months into invoices, and `report`, `history` and their like turn those
//! into tables. Only `source` and `app` do any I/O.

mod account;
mod aging;
mod alert;
pub mod app;
mod calendar;
mod catalog;
mod compare;
mod digits;
mod discount;
mod export;
mod fields;
mod filter;
mod find;
mod history;
mod input;
mod invoice;
mod journal;
mod ledger;
mod line;
mod load;
mod money;
mod options;
mod pricing;
mod problem;
mod rating;
mod record;
mod reminder;
mod render;
mod report;
#[cfg(test)]
mod scratch;
mod source;
mod table;
mod tax;
#[cfg(test)]
mod testing;
mod timeline;
mod token;
mod usage;
mod wrap;
