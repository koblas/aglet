//! The AGL interpreter and test runner (DOC-SPEC 15, "Interpreter"; DOC-SPEC
//! 12, "Tests"; design notes 028 and 033).
//!
//! It reads only the intermediate form ([`agl_ir::Program`]). [`run_tests`]
//! runs each test function and returns a [`TestRun`], whose
//! [`TestRun::render`] is the text `agl test` prints and whose
//! [`TestResult::to_json`] is its `--json` line. [`eval_constants`]
//! evaluates every constant for `agl check`. Every fault a program can hit
//! ends its own test or constant; nothing here panics on a program.

mod consts;
mod eval;
mod jsontext;
mod limits;
mod natives;
mod sched;
mod select;
mod seq;
mod value;
mod world;

pub use consts::{ConstFault, FaultKind, eval_constants};
pub use limits::{COMPILE_TIME_STEPS, Limits, STACK_SIZE, heap_now};
pub use natives::members as native_members;

use agl_ir::{Loc, Program};
use eval::{Interp, Stop};
use std::fmt::Write;

/// What kind of failure ended or marked a test.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureKind {
    /// A failed `t.equal`, `t.not_equal` or `t.check`; the test went on.
    Check,
    /// `t.fail(reason)`.
    Fail,
    /// A trap (DOC-SPEC 9); [`Failure::trap`] names its kind.
    Trap,
    /// The test returned `Err`.
    ReturnedErr,
    /// A construct the bootstrap interpreter does not run yet.
    NotBuilt,
    /// A broken invariant of the toolchain itself.
    Internal,
    /// No task could run and no timer was pending (DOC-SPEC 11).
    Deadlock,
}

impl FailureKind {
    pub fn as_str(self) -> &'static str {
        match self {
            FailureKind::Check => "check",
            FailureKind::Fail => "fail",
            FailureKind::Trap => "trap",
            FailureKind::ReturnedErr => "returned-err",
            FailureKind::NotBuilt => "not-built",
            FailureKind::Internal => "internal",
            FailureKind::Deadlock => "deadlock",
        }
    }
}

/// A source position: a package-relative path, and a line and column
/// counted from 1.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Position {
    pub file: String,
    pub line: u32,
    pub col: u32,
}

/// One failure of a test.
#[derive(Clone, Debug)]
pub struct Failure {
    pub kind: FailureKind,
    /// The trap kind, for [`FailureKind::Trap`]: `Overflow`, `Contract`…
    pub trap: Option<&'static str>,
    /// The first line of the report.
    pub message: String,
    /// The lines under it (a check's `got` and `want`).
    pub lines: Vec<String>,
    pub at: Option<Position>,
}

impl Failure {
    /// The text lines `agl test` prints for it.
    fn text(&self) -> Vec<String> {
        let first = match &self.at {
            Some(p) => format!("{}:{}:{}: {}", p.file, p.line, p.col, self.message),
            None => self.message.clone(),
        };
        std::iter::once(first)
            .chain(self.lines.iter().map(|l| format!("  {l}")))
            .collect()
    }

    fn to_json(&self) -> serde_json::Value {
        let span = self.at.as_ref().map(
            |p| serde_json::json!({ "file": p.file, "start": { "line": p.line, "col": p.col } }),
        );
        serde_json::json!({
            "kind": self.kind.as_str(),
            "trap": self.trap,
            "message": self.message,
            "lines": self.lines,
            "span": span,
        })
    }
}

/// How one test ended.
#[derive(Debug)]
pub struct TestResult {
    pub name: String,
    /// The failed checks and the reason it stopped. Empty when it passed.
    pub failures: Vec<Failure>,
}

impl TestResult {
    pub fn passed(&self) -> bool {
        self.failures.is_empty()
    }

    /// The test's line and, when it failed, the details under it.
    pub fn render(&self) -> String {
        let mut out = String::new();
        let mark = if self.passed() { "ok  " } else { "FAIL" };
        let _ = writeln!(out, "{mark}  {}", self.name);
        for f in &self.failures {
            for line in f.text() {
                let _ = writeln!(out, "      {line}");
            }
        }
        out
    }

    /// The test's `--json` object (decision TL-4).
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "test": self.name,
            "passed": self.passed(),
            "failures": self.failures.iter().map(Failure::to_json).collect::<Vec<_>>(),
        })
    }
}

/// The results of every test that ran, in order.
#[derive(Debug, Default)]
pub struct TestRun {
    pub results: Vec<TestResult>,
}

impl TestRun {
    pub fn failed(&self) -> usize {
        self.results.iter().filter(|r| !r.passed()).count()
    }

    /// The report `agl test` prints: a line per test, the details of each
    /// failure under it, then a summary.
    pub fn render(&self) -> String {
        let mut out = String::new();
        for r in &self.results {
            out.push_str(&r.render());
        }
        out.push_str(&self.summary());
        out
    }

    /// The summary line, after a blank line when any test ran.
    pub fn summary(&self) -> String {
        let n = self.results.len();
        let failed = self.failed();
        let noun = if n == 1 { "test" } else { "tests" };
        let gap = if n == 0 { "" } else { "\n" };
        format!("{gap}{n} {noun}: {} passed, {failed} failed\n", n - failed)
    }

    /// The summary's `--json` object.
    pub fn summary_json(&self) -> serde_json::Value {
        let n = self.results.len();
        let failed = self.failed();
        serde_json::json!({ "summary": { "tests": n, "passed": n - failed, "failed": failed } })
    }
}

/// Runs every test whose name contains `filter`, under the default limits.
/// Call it on a thread of [`STACK_SIZE`].
pub fn run_tests(prog: &Program, filter: Option<&str>) -> TestRun {
    run_tests_with(prog, filter, Limits::DEFAULT, |_| {})
}

/// [`run_tests`] under `limits`, calling `done` with each result as its
/// test ends, so a caller can report progress before a slow test after it.
/// A test is an isolation boundary: a trap ends that test only.
pub fn run_tests_with(
    prog: &Program,
    filter: Option<&str>,
    limits: Limits,
    done: impl FnMut(&TestResult),
) -> TestRun {
    run_tests_in(prog, filter, limits, false, done)
}

/// [`run_tests_with`], and with `integration` the tests of integration
/// test files too (`agl test --integration`, DOC-SPEC 12).
pub fn run_tests_in(
    prog: &Program,
    filter: Option<&str>,
    limits: Limits,
    integration: bool,
    mut done: impl FnMut(&TestResult),
) -> TestRun {
    let mut interp = Interp::new(prog, limits);
    // Constants are compile-time values (DOC-SPEC 5): evaluate them before
    // any test, so no test's limits pay for them, whichever runs first.
    interp.warm_constants();
    let mut run = TestRun::default();
    for t in &prog.tests {
        if filter.is_some_and(|f| !t.name.contains(f)) || (t.integration && !integration) {
            continue;
        }
        let outcome = interp.run_test(t.func);
        let mut failures = Vec::new();
        for rep in std::mem::take(&mut interp.reports) {
            let mut lines = rep.lines.into_iter();
            let message = lines.next().unwrap_or_default();
            failures.push(Failure {
                kind: FailureKind::Check,
                trap: None,
                message,
                lines: lines.collect(),
                at: Some(position(prog, rep.loc)),
            });
        }
        match outcome {
            Ok(v) => {
                if let Some(e) = err_value(interp.program(), &v) {
                    failures.push(Failure {
                        kind: FailureKind::ReturnedErr,
                        trap: None,
                        message: format!("returned Err({e})"),
                        lines: Vec::new(),
                        at: None,
                    });
                }
            }
            Err(f) => failures.push(stopped(prog, f.stop, f.loc)),
        }
        let result = TestResult {
            name: t.name.clone(),
            failures,
        };
        done(&result);
        run.results.push(result);
    }
    run
}

/// The debug text of the error when `v` is an `Err`.
fn err_value(prog: &Program, v: &value::Value) -> Option<String> {
    let value::Value::Data(d) = v else {
        return None;
    };
    if d.ty != prog.prelude.result || d.variant != Some(1) {
        return None;
    }
    Some(
        d.fields
            .first()
            .map(|e| value::debug(prog, e))
            .unwrap_or_default(),
    )
}

fn stopped(prog: &Program, stop: Stop, loc: Option<Loc>) -> Failure {
    let mut lines = Vec::new();
    let (kind, trap, message) = match stop {
        Stop::Fail(reason) => (FailureKind::Fail, None, format!("t.fail: {reason}")),
        Stop::Trap(kind, what) => (
            FailureKind::Trap,
            Some(kind),
            format!("trap {kind}: {what}"),
        ),
        Stop::Unsupported(what) if what.starts_with("internal error") => {
            (FailureKind::Internal, None, what)
        }
        Stop::Unsupported(what) => (FailureKind::NotBuilt, None, what),
        Stop::Deadlock(report) => {
            lines = report;
            (
                FailureKind::Deadlock,
                None,
                "deadlock: no task can run".into(),
            )
        }
        Stop::Killed => (
            FailureKind::Internal,
            None,
            "internal error: a killed task's stop reached the test".into(),
        ),
        Stop::Faulted | Stop::Cycle(_) | Stop::Unfinished => (
            FailureKind::Internal,
            None,
            "internal error: a stop of the constant evaluator in a test".into(),
        ),
    };
    Failure {
        kind,
        trap,
        message,
        lines,
        at: loc.map(|l| position(prog, l)),
    }
}

/// `file:line:col` of `loc`, as a failure prints it.
pub(crate) fn position_text(prog: &Program, loc: Loc) -> String {
    let p = position(prog, loc);
    format!("{}:{}:{}", p.file, p.line, p.col)
}

fn position(prog: &Program, loc: Loc) -> Position {
    let file = prog
        .files
        .get(loc.file as usize)
        .map_or("?", String::as_str);
    Position {
        file: file.to_string(),
        line: loc.line,
        col: loc.col,
    }
}
