//! An integer operation whose result the interval rules prove fits its
//! type runs no range check; every other one runs it (DOC-SPEC 4,
//! "Overflow"; design 437). The tests' output is the same either way, so
//! this reads the run's count of range checks made.

#![allow(clippy::panic, clippy::expect_used)]

use agl_check::{PackageSource, lower_package};
use agl_interp::{Limits, Options, STACK_SIZE, run_tests_in};
use agl_ir::{Expr, Overflow, Program};

const SOURCE: &str = r#"module app

type Small = Int8 in 0..=10

type Pos = Int8 in 1..=10

type NotMin = Int8 in -127..=127

type Low = Int in -1000..=1000

type Neg = Int8 in -10..=-1

fn sum(a: Small; b: Small) -> Int8 {
  a + b
}

fn quotient(a: Int8, b: Pos) -> Int8 {
  a / b
}

fn flipped(d: NotMin) -> Int8 {
  -d
}

fn magnitude(k: Low) -> Int {
  k.abs()
}

fn chained(a: Small; b: Small) -> Int8 {
  a + b - a * b
}

fn kept_sum(x: Int8) -> Int8 {
  x + x
}

fn kept_quotient(a: Int8, c: Neg) -> Int8 {
  a / c
}

fn kept_abs(n: Int8) -> Int8 {
  n.abs()
}

fn kept_pow(n: Int) -> Int {
  n.pow(2)
}

fn kept_method(x: Int8) -> Int8 {
  x.add(1)
}

fn test_p_sum(t: Test) {
  t.equal(sum(10, b: 10), want: 20)
}

fn test_p_quotient(t: Test) {
  t.equal(quotient(-128, 1), want: -128)
}

fn test_p_flipped(t: Test) {
  t.equal(flipped(-127), want: 127)
}

fn test_p_magnitude(t: Test) {
  t.equal(magnitude(-1000), want: 1000)
}

fn test_p_chained(t: Test) {
  t.equal(chained(10, b: 10), want: -80)
}

fn test_k_sum(t: Test) {
  t.equal(kept_sum(3), want: 6)
}

fn test_k_quotient(t: Test) {
  t.equal(kept_quotient(7, -2), want: -3)
}

fn test_k_abs(t: Test) {
  t.equal(kept_abs(-3), want: 3)
}

fn test_k_pow(t: Test) {
  t.equal(kept_pow(3), want: 9)
}

fn test_k_method(t: Test) {
  t.equal(kept_method(3), want: 4)
}
"#;

/// Each test, and how many range checks it makes.
const EXPECTED: &[(&str, u64)] = &[
    ("test_p_sum", 0),
    ("test_p_quotient", 0),
    ("test_p_flipped", 0),
    ("test_p_magnitude", 0),
    ("test_p_chained", 0),
    ("test_k_sum", 1),
    ("test_k_quotient", 1),
    ("test_k_abs", 1),
    ("test_k_pow", 1),
    ("test_k_method", 1),
];

#[test]
fn proved_operations_run_no_range_check() {
    on_big_stack(check);
}

/// The count is of checks made: the same operation marked `Checked`
/// makes one.
#[test]
fn a_checked_operation_counts_its_check() {
    on_big_stack(demoted);
}

fn on_big_stack(f: fn()) {
    std::thread::Builder::new()
        .stack_size(STACK_SIZE)
        .spawn(f)
        .expect("a thread")
        .join()
        .expect("no panic");
}

fn lowered() -> (Limits, Program) {
    let src = PackageSource {
        manifest: b"[package]\nname = \"app\"\n".to_vec(),
        files: vec![("src/main_test.agl".into(), SOURCE.as_bytes().to_vec())],
    };
    let (report, program) = lower_package(src);
    let program = program.unwrap_or_else(|| {
        let shown: Vec<String> = report
            .files
            .iter()
            .flat_map(|f| &f.diagnostics)
            .map(|d| format!("{} {}", d.code, d.message))
            .collect();
        panic!("the package checks: {shown:#?}")
    });
    (report.limits, program)
}

/// How many range checks test `test` makes, run alone.
fn checked(program: &Program, limits: Limits, test: &str) -> u64 {
    let opts = Options {
        filter: Some(test),
        limits,
        ..Options::default()
    };
    let run = run_tests_in(program, &opts, |_| {});
    assert_eq!(run.results.len(), 1, "{test} runs alone");
    assert_eq!(run.failed(), 0, "{test} passes: {}", run.render());
    run.overflow_checked
}

fn check() {
    let (limits, program) = lowered();
    for &(test, want) in EXPECTED {
        let got = checked(&program, limits, test);
        assert_eq!(got, want, "{test} makes {want} range checks");
    }
}

fn demoted() {
    let (limits, mut program) = lowered();
    let sum = program
        .funcs
        .iter_mut()
        .find(|f| f.name == "app.sum")
        .expect("`sum` is lowered");
    let op = match &mut sum.body {
        Expr::Block {
            tail: Some(tail), ..
        } => tail.as_mut(),
        body => body,
    };
    let Expr::Binary { overflow, .. } = op else {
        panic!("`sum` ends in an operator: {op:?}");
    };
    assert_eq!(*overflow, Overflow::Proved, "`a + b` is proved to fit");
    *overflow = Overflow::Checked;
    assert_eq!(checked(&program, limits, "test_p_sum"), 1);
}

/// Whether `x * 2`, after `fillers` statements and then the two guards
/// that bound `x`, runs its range check.
fn checked_after(fillers: usize) -> bool {
    let mut src = String::from("module app\n\nfn noop() {}\n\nfn g(x: Int8) -> Int8 {\n");
    for _ in 0..fillers {
        src.push_str("  noop()\n");
    }
    src.push_str(
        "  if x > 50 {\n    return 0\n  }\n  if x < -50 {\n    return 0\n  }\n  return x * 2\n}\n",
    );
    let pkg = PackageSource {
        manifest: b"[package]\nname = \"app\"\n".to_vec(),
        files: vec![("src/main.agl".into(), src.into_bytes())],
    };
    let (_, program) = lower_package(pkg);
    let program = program.expect("the package checks");
    let g = program
        .funcs
        .iter()
        .find(|f| f.name == "app.g")
        .expect("`g` is lowered");
    // `x * 2` is the one operation that can be checked: `-50` is proved.
    format!("{:?}", g.body).contains("overflow: Checked")
}

/// The proof looks at no more than `MAX_LOOK` earlier statements of a
/// block (decision IV-12): with 1019 before them both guards are in
/// reach, with 1020 the second is not. Pins the count `narrow` keeps
/// when it reads a block's guards from its cache (#489).
#[test]
fn guards_past_the_look_limit_prove_nothing() {
    on_big_stack(|| {
        assert!(!checked_after(0), "the guards prove `x * 2` fits");
        assert!(!checked_after(1019), "both guards are in reach");
        assert!(checked_after(1020), "the second guard is out of reach");
    });
}
