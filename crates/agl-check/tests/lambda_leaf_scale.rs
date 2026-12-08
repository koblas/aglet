//! Checking a list of held lambda leaves (design 523) grows linearly with
//! the list: each element's expected type looks up the list's first live
//! element in amortized O(1), not by a scan over the placeholders before
//! it.

// reason: a test harness; a slow check should stop the test.
#![allow(clippy::panic)]

use agl_check::{PackageSource, check_package};
use std::time::{Duration, Instant};

/// A package calling a generic function with a list of `n` lambda
/// leaves, each held for the call's join.
fn package(n: usize) -> PackageSource {
    let leaves = vec!["fn(x) { x }"; n].join(", ");
    let src = format!(
        "module app\n\nfn mixl<T>(a: List<fn(Int) -> Int>; b: T) -> T {{ b }}\n\n\
         fn t() -> Int {{\n  let _ = mixl([{leaves}], b: 1)\n  return 0\n}}\n"
    );
    PackageSource {
        manifest: b"[package]\nname = \"app\"\n".to_vec(),
        files: vec![("src/main.agl".to_string(), src.into_bytes())],
    }
}

/// The fastest of three checks of a list of `n` leaves.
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
fn held_leaves_check_in_linear_time() {
    let small = fastest(4_000);
    let large = fastest(32_000);
    // Linear is a ratio near 8, quadratic near 64.
    let ratio = large.as_secs_f64() / small.as_secs_f64().max(1e-6);
    if ratio > 24.0 {
        panic!("8x the leaves took {ratio:.1}x as long ({small:?} -> {large:?})");
    }
}
