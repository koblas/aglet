//! Finding the changes that nothing reads grows linearly with the body
//! (DOC-SPEC 7, design 1017): neither an `if`, a loop nor a jump may cost
//! what is live around it.

// reason: a test harness; a slow check should stop the test.
#![allow(clippy::panic)]

use agl_check::{PackageSource, check_package};
use std::fmt::Write as _;
use std::time::{Duration, Instant};

/// A function with `n` variables, each changed by its own `steps`. With
/// `read`, all are read at its end, so that all are live at each step.
fn package(n: usize, steps: fn(usize) -> String, read: bool) -> PackageSource {
    let mut body = String::new();
    let mut reads = String::new();
    for i in 0..n {
        body.push_str(&steps(i));
        if read {
            let _ = writeln!(reads, "  sum = sum + v{i}");
        }
    }
    let src = format!(
        "module app\n\npub fn f(k: Int) -> Int {{\n{body}  var sum = 0\n{reads}  return sum\n}}\n"
    );
    PackageSource {
        manifest: b"[package]\nname = \"app\"\n".to_vec(),
        files: vec![("src/main.agl".to_string(), src.into_bytes())],
    }
}

/// An `if` and a loop, which a `return` and a `break` leave.
fn branch_and_loop(i: usize) -> String {
    format!(
        "  var v{i} = 0\n  if k > {i} {{\n    v{i} = k\n    if k == 2 {{\n      return v{i}\n    }}\n  }}\n  \
         for x in 0..<k {{\n    v{i} = v{i} + x\n    if x > 3 {{\n      break\n    }}\n  }}\n"
    )
}

/// Three loops, one in another: a body is walked once more for each loop
/// around it, so the depth is the same for every `n`.
fn nested_loops(i: usize) -> String {
    format!(
        "  var v{i} = 0\n  for x in 0..<k {{\n    for y in 0..<x {{\n      while v{i} < y {{\n        \
         v{i} = v{i} + 1\n        if v{i} == {i} {{\n          break\n        }}\n      }}\n      \
         if y > 3 {{\n        continue\n      }}\n    }}\n    v{i} = v{i} + x\n  }}\n"
    )
}

/// The least time that five checks of `n` variables take. Every variable
/// has the one report when nothing reads it, and nothing else has any.
fn fastest(n: usize, steps: fn(usize) -> String, read: bool) -> Duration {
    (0..5)
        .map(|_| {
            let pkg = package(n, steps, read);
            let start = Instant::now();
            let checked = check_package(pkg);
            let took = start.elapsed();
            let mut found = 0;
            for d in checked.files.iter().flat_map(|f| &f.diagnostics) {
                assert_eq!(d.code, "name-change-unused", "{}", d.message);
                found += 1;
            }
            assert_eq!(found, if read { 0 } else { n });
            took
        })
        .min()
        .unwrap_or_default()
}

fn grows_linearly(steps: fn(usize) -> String, read: bool) {
    let small = fastest(500, steps, read);
    let large = fastest(4_000, steps, read);
    // Linear is a ratio near 8, quadratic near 64.
    let ratio = large.as_secs_f64() / small.as_secs_f64().max(1e-6);
    if ratio > 24.0 {
        panic!("8x the variables took {ratio:.1}x as long ({small:?} -> {large:?})");
    }
}

#[test]
fn unread_changes_check_in_linear_time() {
    grows_linearly(branch_and_loop, true);
}

#[test]
fn nested_loops_check_in_linear_time() {
    grows_linearly(nested_loops, true);
}

/// Each step's changes are read by its own next pass at most.
#[test]
fn reported_changes_check_in_linear_time() {
    grows_linearly(
        |i| {
            format!(
                "  var v{i} = 0\n  for x in 0..<k {{\n    for y in 0..<x {{\n      v{i} = v{i} + y\n      \
                 if y > 3 {{\n        break\n      }}\n    }}\n    v{i} = v{i} + x\n  }}\n"
            )
        },
        false,
    );
}
