//! A test that traps gives back what it held: the next test starts from
//! the same live heap, so running more trapping tests does not raise the
//! process's memory (decision TL-3). Its own test binary, so no other
//! test's allocations share the process-wide count.

#![allow(clippy::panic, clippy::expect_used)]

use agl_check::{PackageSource, lower_package};
use agl_interp::{STACK_SIZE, heap_now, run_tests_with};

const MANIFEST: &str = "[package]\nname = \"app\"\n\n[bootstrap.limits]\nheap_mib = 8\n";

const TESTS: &str = r#"module app

import std.list

fn test_grows_past_the_limit(t: Test) {
  var xs = [1]
  for {
    xs = list.concat([xs, xs])
  }
  t.equal(xs.len(), want: 0)
}

fn test_appends_to_itself(t: Test) {
  var xs = [1, 2, 3]
  for {
    let copy = xs
    xs.append(copy)
  }
  t.equal(xs.len(), want: 0)
}

fn test_recurses_without_end(t: Test) {
  t.equal(down(0), want: 0)
}

fn down(n: Int) -> Int {
  down(n + 1)
}
"#;

#[test]
fn trapping_tests_leave_the_heap_where_it_was() {
    std::thread::Builder::new()
        .stack_size(STACK_SIZE)
        .spawn(check)
        .expect("a thread")
        .join()
        .expect("no panic");
}

fn check() {
    let src = PackageSource {
        manifest: MANIFEST.as_bytes().to_vec(),
        files: vec![("src/main_test.agl".into(), TESTS.as_bytes().to_vec())],
    };
    let (report, program) = lower_package(src);
    let program = program.unwrap_or_else(|| panic!("the package checks: {report:?}"));
    let mut traps = 0;
    let run = |traps: &mut usize| {
        let r = run_tests_with(&program, None, report.limits, |_| {});
        *traps += r.results.iter().filter(|t| !t.passed()).count();
    };
    // A first run warms what the process keeps (buffers, interned text).
    run(&mut traps);
    let base = heap_now();
    for _ in 0..5 {
        run(&mut traps);
    }
    let after = heap_now();
    assert_eq!(traps, 18, "every test traps each run");
    assert!(
        after <= base + (256 << 10),
        "live heap grew from {base} to {after} bytes over five runs of trapping tests"
    );
}
