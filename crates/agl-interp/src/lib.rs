//! The AGL interpreter and test runner (DOC-SPEC 15, "Interpreter"; DOC-SPEC
//! 12, "Tests"; design note 028).
//!
//! It reads only the intermediate form ([`agl_ir::Program`]). [`run_tests`]
//! runs each test function and returns a [`TestRun`], whose
//! [`TestRun::render`] is the text `agl test` prints. Every fault a program
//! can hit ends its own test; nothing here panics on a program.

mod eval;
mod natives;
mod seq;
mod value;

pub use natives::members as native_members;

use agl_ir::{Loc, Program};
use eval::{Failure, Interp, Stop};
use std::fmt::Write;

/// The stack size the caller should run [`run_tests`] (and the lowering
/// before it) on: the evaluator recurses over the program's tree, and its
/// own depth limit is sized to fit in this.
pub const STACK_SIZE: usize = 1 << 30;

/// How one test ended.
#[derive(Debug)]
pub struct TestResult {
    pub name: String,
    /// The failed checks and the reason it stopped, as lines of text.
    /// Empty when it passed.
    pub failures: Vec<String>,
}

impl TestResult {
    pub fn passed(&self) -> bool {
        self.failures.is_empty()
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
}

impl TestResult {
    /// The test's line and, when it failed, the details under it.
    pub fn render(&self) -> String {
        let mut out = String::new();
        let mark = if self.passed() { "ok  " } else { "FAIL" };
        let _ = writeln!(out, "{mark}  {}", self.name);
        for line in &self.failures {
            let _ = writeln!(out, "      {line}");
        }
        out
    }
}

/// Runs every test whose name contains `filter`.
pub fn run_tests(prog: &Program, filter: Option<&str>) -> TestRun {
    run_tests_with(prog, filter, |_| {})
}

/// [`run_tests`], calling `done` with each result as its test ends, so a
/// caller can report progress before a slow test after it.
pub fn run_tests_with(
    prog: &Program,
    filter: Option<&str>,
    mut done: impl FnMut(&TestResult),
) -> TestRun {
    let mut interp = Interp::new(prog);
    let mut run = TestRun::default();
    for t in &prog.tests {
        if filter.is_some_and(|f| !t.name.contains(f)) {
            continue;
        }
        let outcome = interp.run_test(t.func);
        let mut failures = Vec::new();
        for rep in std::mem::take(&mut interp.reports) {
            let mut lines = rep.lines.into_iter();
            if let Some(first) = lines.next() {
                failures.push(format!("{}: {first}", place(prog, rep.loc)));
            }
            failures.extend(lines.map(|l| format!("  {l}")));
        }
        match outcome {
            Ok(v) => {
                if let Some(e) = err_value(interp.program(), &v) {
                    failures.push(format!("returned Err({e})"));
                }
            }
            Err(f) => failures.push(stopped(prog, &f)),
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

fn stopped(prog: &Program, f: &Failure) -> String {
    let text = match &f.stop {
        Stop::Fail(reason) => format!("t.fail: {reason}"),
        Stop::Trap(kind, what) => format!("trap {kind}: {what}"),
        Stop::Unsupported(what) => what.clone(),
    };
    match f.loc {
        Some(loc) => format!("{}: {text}", place(prog, loc)),
        None => text,
    }
}

fn place(prog: &Program, loc: Loc) -> String {
    let file = prog
        .files
        .get(loc.file as usize)
        .map_or("?", String::as_str);
    format!("{file}:{}:{}", loc.line, loc.col)
}
