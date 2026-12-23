//! A call whose arguments prove a `requires` clause of its callee skips
//! that clause at run time; every other call checks it (design 436;
//! decisions RQ-6, RQ-7, RQ-8). The tests' output is the same either way,
//! so this reads the run's count of clauses evaluated.

#![allow(clippy::panic, clippy::expect_used)]

use agl_check::{PackageSource, lower_package};
use agl_interp::{Limits, Options, STACK_SIZE, run_tests_in};
use agl_ir::{Expr, Program};

const SOURCE: &str = r#"module app

import std.rand
import app.limits

fn positive(n: Int) -> Int
  requires n > 0
{ n }

fn in_range(n: Int) -> Int
  requires n >= 0 && n <= 100
  requires n != 50
{ n }

fn doubled(n: Int) -> Int
  requires n * 2 >= 0
{ n }

fn either(n: Int) -> Int
  requires n * 2 > 0 || n >= 0
{ n }

fn small(n: Int8) -> Int8
  requires n.abs() >= 0
{ n }

fn quotient(n: Int) -> Int
  requires n / -1 != 0
{ n }

fn three() -> Int { 3 }

fn may_overflow(n: Int) -> Int {
  if n >= 0 {
    return doubled(n)
  }
  return 0
}

fn kleene(n: Int) -> Int {
  if n >= 0 {
    return either(n)
  }
  return 0
}

fn abs_of(n: Int8) -> Int8 {
  small(n)
}

fn divide(n: Int) -> Int {
  if n < 0 {
    return quotient(n)
  }
  return 1
}

fn half_proved(n: Int) -> Int {
  if n >= 0 && n <= 100 {
    return in_range(n)
  }
  return 0
}

fn ratio(n: Int; d: Int) -> Int
  requires d > 0 && n / d >= 0
{ n }

fn guarded_ratio(n: Int; d: Int) -> Int {
  if d > 0 && n >= 0 {
    return ratio(n, d: d)
  }
  return 0
}

fn per(n: Int; d: Positive) -> Int
  requires n / d >= 0
{ n }

fn either_side(n: Int; m: Int) -> Int
  requires n >= 0 || m > 5
{ n }

fn left_known(n: Int; m: Int) -> Int {
  if n >= 0 {
    return either_side(n, m: m)
  }
  return 0
}

fn pick<T>(xs: List<T>, at: Int) -> Int
  requires at >= 0
{ at }

type Score = Int in 0..=100

impl Score {
  fn above(self, floor: Int) -> Bool
    requires self >= 0
  {
    self > floor
  }
}

fn score_above(s: Score) -> Bool {
  s.above(10)
}

fn via_positive(p: Positive) -> Int {
  positive(p)
}

fn direct() -> Int {
  positive(3)
}

fn test_c_proved(t: Test) {
  t.equal(positive(3), want: 3)
}

fn test_c_both_proved(t: Test) {
  t.equal(in_range(7), want: 7)
}

fn test_c_unknown(t: Test) {
  t.equal(positive(three()), want: 3)
}

fn test_c_value(t: Test) {
  let f: fn(Int) -> Int = positive
  t.equal(f(3), want: 3)
}

fn test_c_mul(t: Test) {
  t.equal(may_overflow(3), want: 3)
}

fn test_c_kleene(t: Test) {
  t.equal(kleene(3), want: 3)
}

fn test_c_abs(t: Test) {
  t.equal(abs_of(3), want: 3)
}

fn test_c_divide(t: Test) {
  t.equal(divide(-3), want: -3)
}

fn test_c_half(t: Test) {
  t.equal(half_proved(7), want: 7)
}

fn test_c_std(t: Test) {
  var g = rand.Seeded.from(1)
  t.equal(g.int(low: 3, high: 3), want: 3)
}

fn test_c_ratio(t: Test) {
  t.equal(guarded_ratio(6, d: 3), want: 6)
}

fn test_c_points_ratio(t: Test) {
  t.equal(ratio(6, d: 3), want: 6)
}

fn test_c_per(t: Test) {
  t.equal(per(6, d: 3), want: 6)
}

fn test_c_either_side(t: Test) {
  t.equal(left_known(4, m: 0), want: 4)
}

fn test_c_generic_proved(t: Test) {
  t.equal(pick(["a"], 1), want: 1)
}

fn test_c_generic_unknown(t: Test) {
  t.equal(pick(["a"], three()), want: 3)
}

fn test_c_receiver(t: Test) {
  t.equal(score_above(40), want: true)
}

fn test_c_positive(t: Test) {
  t.equal(via_positive(3), want: 3)
}

fn test_c_module(t: Test) {
  t.equal(limits.bounded(5), want: 5)
}

fn test_c_direct(t: Test) {
  t.equal(direct(), want: 3)
}

type Span = { low: Int, high: Int }
  ensures low <= high

type Outer = { span: Span, top: Int }
  ensures top >= 0

fn grow(n: mut Int; by: Int) {
  n = n + by
}

fn test_c_made_proved(t: Test) {
  t.equal(Span(low: 1, high: 3).high, want: 3)
}

fn test_c_made_unknown(t: Test) {
  t.equal(Span(low: 1, high: three()).high, want: 3)
}

fn test_c_updated(t: Test) {
  let s = Span(low: 1, high: 3)
  t.equal(Span(low: 2, ..s).low, want: 2)
}

fn test_c_assigned(t: Test) {
  var o = Outer(span: Span(low: 1, high: 3), top: 1)
  o.top = 5
  t.equal(o.top, want: 5)
}

fn test_c_nested(t: Test) {
  var o = Outer(span: Span(low: 1, high: 3), top: 1)
  o.span.low = 2
  t.equal(o.span.low, want: 2)
}

fn test_c_passed(t: Test) {
  var o = Outer(span: Span(low: 1, high: 3), top: 1)
  grow(mut o.top, by: 4)
  t.equal(o.top, want: 5)
}
"#;

/// A second module of the package, its callee proved from another.
const LIMITS: &str = r#"module app.limits

pub fn bounded(n: Int) -> Int
  requires n >= 0
{ n }
"#;

/// Each test, and how many `requires` clauses it evaluates.
const EXPECTED: &[(&str, u64)] = &[
    ("test_c_proved", 0),
    ("test_c_both_proved", 0),
    ("test_c_unknown", 1),
    // The same proved argument through a function value.
    ("test_c_value", 1),
    // True at every value, but each may overflow (RQ-6).
    ("test_c_mul", 1),
    ("test_c_kleene", 1),
    ("test_c_abs", 1),
    ("test_c_divide", 1),
    // The first clause proved, the second not.
    ("test_c_half", 1),
    // A std native checks its own condition: no clause.
    ("test_c_std", 0),
    // `n / d` divides by a divisor that may be zero at `d`'s declared
    // `Int`: that comparison is never proved, even where the guard, or
    // a literal, keeps `d` above zero (DOC-SPEC 12; RQ-3).
    ("test_c_ratio", 1),
    ("test_c_points_ratio", 1),
    // The same quotient by a `Positive` divisor is proved.
    ("test_c_per", 0),
    // `true || unknown` reads true, yet the right side is not decided:
    // kept, a conservative choice (RQ-6).
    ("test_c_either_side", 1),
    ("test_c_generic_proved", 0),
    ("test_c_generic_unknown", 1),
    // A refinement receiver, its type's range proving `self >= 0`.
    ("test_c_receiver", 0),
    ("test_c_positive", 0),
    // A callee in another module of the package.
    ("test_c_module", 0),
    ("test_c_direct", 0),
    // Record invariants (design 937): a proved site runs nothing.
    ("test_c_made_proved", 0),
    ("test_c_made_unknown", 1),
    ("test_c_updated", 1),
    ("test_c_assigned", 0),
    // `o.span`, then `o`, whose own field `top` was not written.
    ("test_c_nested", 2),
    ("test_c_passed", 1),
];

#[test]
fn proved_requires_clauses_are_not_checked() {
    on_big_stack(check);
}

/// A `proved` mask of another length than the callee's clauses checks
/// every clause, even where it marks the first one proved (design 436).
#[test]
fn a_misaligned_mask_checks_every_clause() {
    on_big_stack(misaligned);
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
        files: vec![
            ("src/main_test.agl".into(), SOURCE.as_bytes().to_vec()),
            ("src/limits/limits.agl".into(), LIMITS.as_bytes().to_vec()),
        ],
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

/// How many `requires` clauses test `test` evaluates, run alone: the
/// generated contract tests are left out.
fn checked(program: &Program, limits: Limits, test: &str) -> u64 {
    let opts = Options {
        filter: Some(test),
        limits,
        ..Options::default()
    };
    let run = run_tests_in(program, &opts, |_| {});
    assert_eq!(run.results.len(), 1, "{test} runs alone");
    assert_eq!(run.failed(), 0, "{test} passes: {}", run.render());
    run.requires_checked
}

fn check() {
    let (limits, program) = lowered();
    for &(test, want) in EXPECTED {
        let got = checked(&program, limits, test);
        assert_eq!(got, want, "{test} checks {want} clauses");
    }
}

fn misaligned() {
    let (limits, mut program) = lowered();
    let direct = program
        .funcs
        .iter_mut()
        .find(|f| f.name == "app.direct")
        .expect("`direct` is lowered");
    let call = match &mut direct.body {
        Expr::Block {
            tail: Some(tail), ..
        } => tail.as_mut(),
        body => body,
    };
    let Expr::Call { proved, .. } = call else {
        panic!("`direct` ends in a call: {call:?}");
    };
    assert_eq!(&**proved, &[true], "the call proves its one clause");
    *proved = Box::new([true, true]);
    assert_eq!(checked(&program, limits, "test_c_direct"), 1);
}
