//! Checking a `var` that is assigned and refused at a refined type many
//! times grows linearly (design 612): whether declaring its type would
//! clear the refusal is worked out once per `var` and type, not at each
//! refused read.

// reason: a test harness; a slow check should stop the test.
#![allow(clippy::panic)]

use agl_check::{PackageSource, check_package};
use std::time::{Duration, Instant};

/// A package with one `var` assigned `n` times, each assignment followed
/// by a read refused at `Natural`.
fn package(n: usize) -> PackageSource {
    let steps = "  s = s + 1\n  t = need(s)\n".repeat(n);
    let src = format!(
        "module app\n\nfn need(n: Natural) -> Natural {{ n }}\n\n\
         fn f() -> Natural {{\n  var s = 0\n  var t: Natural = 0\n{steps}  return t\n}}\n"
    );
    PackageSource {
        manifest: b"[package]\nname = \"app\"\n".to_vec(),
        files: vec![("src/main.agl".to_string(), src.into_bytes())],
    }
}

/// The fastest of three checks of `n` assignments and reads.
fn fastest(n: usize) -> Duration {
    (0..3)
        .map(|_| {
            let pkg = package(n);
            let start = Instant::now();
            let _ = check_package(pkg);
            start.elapsed()
        })
        .min()
        .unwrap_or_default()
}

#[test]
fn refused_var_reads_check_in_linear_time() {
    let small = fastest(500);
    let large = fastest(4_000);
    // Linear is a ratio near 8, quadratic near 64.
    let ratio = large.as_secs_f64() / small.as_secs_f64().max(1e-6);
    if ratio > 24.0 {
        panic!("8x the reads took {ratio:.1}x as long ({small:?} -> {large:?})");
    }
}
