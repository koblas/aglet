//! Finding a change that rests on an earlier look (DOC-SPEC 11, design 1089)
//! has no limit on the looks behind it, and stays cheap in a body with
//! thousands of them.

// reason: a test harness; a slow check should stop the test.
#![allow(clippy::panic)]

use agl_check::{PackageSource, check_package};
use std::time::{Duration, Instant};

const STALE: &str = "task-locked-value-stale";

/// The name and the related spans of each error in a function with `n` of
/// `steps` and then `end`, and the time to check it.
fn check(n: usize, step: fn(usize) -> String, end: &str) -> (Vec<(&'static str, usize)>, Duration) {
    let steps: String = (0..n).map(step).collect();
    let src = format!(
        "module app\n\nimport std.task\n\npub fn f(io: Io, a: task.Locked<Int>; b: task.Locked<Int>) \
         -> Result<(), Cancelled> {{\n  var sum = 0\n{steps}{end}  return Ok(())\n}}\n"
    );
    let pkg = PackageSource {
        manifest: b"[package]\nname = \"app\"\n".to_vec(),
        files: vec![("src/main.agl".to_string(), src.into_bytes())],
    };
    let start = Instant::now();
    let checked = check_package(pkg);
    let took = start.elapsed();
    let found = (checked.files.iter().flat_map(|f| &f.diagnostics))
        .filter(|d| !d.code.starts_with("format-"))
        .map(|d| (d.code, d.related.len()))
        .collect();
    (found, took)
}

/// A read right after a change, so each one is a split read by itself.
fn sum_up(_: usize) -> String {
    "  a.with(io, fn(mut n) { n = n + 1 })?\n  sum = sum + a.read(io)?\n".to_string()
}

fn leave(i: usize) -> String {
    format!("  if a.read(io)? > {i} {{\n    return Ok(())\n  }}\n")
}

fn leave_and_change(i: usize) -> String {
    format!("{}  a.with(io, fn(mut n) {{ n = n + 1 }})?\n", leave(i))
}

/// The variable is assigned in each branch and never holds a look.
fn assign(i: usize) -> String {
    format!(
        "  if sum > {i} {{\n    sum = {i}\n    if sum > 3 {{\n      sum = sum + 1\n    }}\n  }}\n"
    )
}

/// Every look that the one stale change rests on is behind that one report,
/// and looks at another cell do not hide those at this one.
#[test]
fn one_change_rests_on_any_number_of_looks() {
    let put = "  a.with(io, fn(mut n) { n = sum })?\n";
    assert_eq!(check(300, sum_up, put).0, [(STALE, 1)]);
    let other = "  sum = sum + b.read(io)?\n  b.with(io, fn(mut n) { n = sum })?\n";
    let (found, _) = check(300, sum_up, other);
    assert_eq!(found.iter().filter(|(code, _)| *code == STALE).count(), 1);
    // The splits are at `a`, which no stale change is at.
    assert_eq!(found.len(), 301);
}

/// `reports` gives the count of errors for `n` steps, each one from here:
/// another error in the body would leave it unjudged.
fn grows_linearly(step: fn(usize) -> String, end: &str, reports: fn(usize) -> usize) {
    let fastest = |n| {
        let took = (0..5).map(|_| {
            let (found, took) = check(n, step, end);
            assert_eq!(found, vec![(STALE, 1); reports(n)]);
            took
        });
        took.min().unwrap_or_default()
    };
    let small = fastest(500);
    let large = fastest(4_000);
    // Linear is a ratio near 8, quadratic near 64.
    let ratio = large.as_secs_f64() / small.as_secs_f64().max(1e-6);
    if ratio > 24.0 {
        panic!("8x the looks took {ratio:.1}x as long ({small:?} -> {large:?})");
    }
}

#[test]
fn looks_in_one_value_check_in_linear_time() {
    grows_linearly(sum_up, "  a.with(io, fn(mut n) { n = sum })?\n", |_| 1);
}

#[test]
fn early_exits_check_in_linear_time() {
    let end = "  sum = 1\n  a.with(io, fn(mut n) { n = n + sum })?\n";
    grows_linearly(leave, end, |_| 1);
}

#[test]
fn stale_changes_check_in_linear_time() {
    let end = "  sum = 1\n  b.with(io, fn(mut n) { n = n + sum })?\n";
    grows_linearly(leave_and_change, end, |n| n);
}

#[test]
fn unseen_locals_check_in_linear_time() {
    let end = "  let now = a.read(io)?\n  a.with(io, fn(mut n) { n = now + sum })?\n";
    grows_linearly(assign, end, |_| 1);
}
