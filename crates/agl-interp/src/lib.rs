//! The AGL interpreter and test runner (DOC-SPEC 15, "Interpreter"; DOC-SPEC
//! 12, "Tests"; design notes 028 and 033).
//!
//! It reads only the intermediate form ([`agl_ir::Program`]). [`run_tests`]
//! runs each test function and returns a [`TestRun`], whose
//! [`TestRun::render`] is the text `agl test` prints and whose
//! [`TestResult::to_json`] is its `--json` line. [`eval_constants`]
//! evaluates every constant for `agl check`. Every fault a program can hit
//! ends its own test or constant; nothing here panics on a program.

mod backed;
mod constants;
mod consts;
mod counted;
mod eval;
mod forall;
mod host;
// The HTTP/1.1 codec `agl-rt` compiles too, so both backends speak alike
// (design 849).
// reason: some of it only `agl-rt` calls.
#[allow(dead_code)]
#[path = "../../agl-rt/src/http1.rs"]
mod http1;
// `agl-rt`'s hash of a table's keys and where it puts them: one
// implementation, so one seed gives one walk order (design 962).
// reason: some of it only `agl-rt` calls.
#[allow(dead_code)]
#[path = "../../agl-rt/src/hash.rs"]
mod hash;
mod jsontext;
mod limits;
mod natives;
mod ordered;
mod probe;
mod sched;
mod select;
mod seq;
mod slots;
mod table;
mod trace;
mod value;
mod world;

pub use backed::{Unordered, few_sets, makes_unordered};
pub use consts::{ConstFault, FaultKind, eval_constants};
pub use limits::{COMPILE_TIME_STEPS, Limits, STACK_SIZE, heap_now};
pub use natives::members as native_members;
pub use natives::ordering_members;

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
    /// The test passed its step budget (decision TL-13).
    Steps,
    /// A foreign call with no stand-in registered (DOC-SPEC 8, rule 5;
    /// decision SI-1).
    NoStandIn,
    /// A test API used against its rule (decisions SI-2, TS-R1).
    Misuse,
    /// No generated value met a refinement, or a contract test's
    /// `requires` left under 100 of the argument sets drawn, or none when
    /// every one was tried (E0830; designs 427, 1091), or a prose law's
    /// overflows did.
    Generation,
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
            FailureKind::Steps => "steps",
            FailureKind::NoStandIn => "no-stand-in",
            FailureKind::Misuse => "misuse",
            FailureKind::Generation => "generation",
        }
    }
}

/// The heap bytes one return trace holds, and those every live trace holds
/// now (decision TR-8): for the test that checks them against the
/// allocator (`tests/trace_cost.rs`, decision TR-10), not for callers.
#[doc(hidden)]
pub fn trace_probe() -> (usize, usize) {
    (trace::COST, trace::live_bytes())
}

/// The copies of a shared collection buffer a `mut self` member made, and
/// the sequence pulls, counted so far in this process: for the tests that
/// pin in-place update and linear `chain` (`crates/agl/tests/work.rs`), not
/// for callers.
#[doc(hidden)]
pub fn work_probe() -> (usize, usize) {
    probe::counts()
}

/// The sequences `chain` cursors copied into queues of their own, counted
/// so far in this process: for the test that pins `split_first` over a
/// long chain (IN-G3), not for callers.
#[doc(hidden)]
pub fn queue_probe() -> usize {
    probe::queue_copies()
}

/// The items and chunk headers `Map` and `Set` inserts and removes moved,
/// counted so far in this process: for the test that pins their cost
/// (#377), not for callers.
#[doc(hidden)]
pub fn shift_probe() -> usize {
    probe::shifts()
}

/// Makes every run in this process copy a value's storage wherever it
/// would share it or update it in place, from now on: there is no way
/// back. For the test that checks a program cannot tell the two apart
/// (DOC-SPEC 15, "Memory safety is a property of the runtime"; design 940;
/// `crates/agl/tests/copy_suite.rs`), alone in its test binary, not for
/// callers. The copies count against [`Limits::heap`]. It does nothing in
/// a release build, which leaves the mode out.
#[doc(hidden)]
pub fn always_copy() {
    counted::always_copy();
}

/// What [`always_copy`] did so far in this process: the copies it made,
/// and the clones and writes it met of storage that already had a second
/// owner, which must be none.
#[doc(hidden)]
pub fn copy_probe() -> (usize, usize) {
    counted::counts()
}

/// A source position: a package-relative path, and a line and column
/// counted from 1.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Position {
    pub file: String,
    pub line: u32,
    pub col: u32,
}

impl Position {
    /// The position `text` is, when it reads as `path:line:col` exactly as
    /// one is written: a raised trap's location may be any text.
    fn read(text: &str) -> Option<Position> {
        let mut parts = text.rsplitn(3, ':');
        let (col, line, file) = (parts.next()?, parts.next()?, parts.next()?);
        let number = |s: &str| {
            let n: u32 = s.parse().ok()?;
            (n > 0 && n.to_string() == s).then_some(n)
        };
        Some(Position {
            file: (!file.is_empty()).then(|| file.to_string())?,
            line: number(line)?,
            col: number(col)?,
        })
    }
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
    /// For [`FailureKind::ReturnedErr`]: the error's return trace, origin
    /// first (DOC-SPEC 9), and how many later positions it dropped.
    pub return_trace: Vec<TraceSite>,
    pub trace_dropped: u32,
}

/// One position of a return trace and what recorded it: `Err(…)`, `?`,
/// `select`, or a std member's name (decision TR-1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TraceSite {
    pub at: Position,
    pub label: String,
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
            .chain(self.trace_text().into_iter().map(|l| format!("  {l}")))
            .collect()
    }

    /// `return trace:`, then a line per position with the positions
    /// padded to one width, then the count dropped (decision TR-5).
    fn trace_text(&self) -> Vec<String> {
        if self.return_trace.is_empty() {
            return Vec::new();
        }
        let at = |p: &Position| format!("{}:{}:{}", p.file, p.line, p.col);
        let width = self
            .return_trace
            .iter()
            .map(|s| at(&s.at).len())
            .max()
            .unwrap_or(0);
        let mut out = vec!["return trace:".to_string()];
        for s in &self.return_trace {
            out.push(format!("  {:width$}  {}", at(&s.at), s.label));
        }
        if self.trace_dropped > 0 {
            out.push(format!("  … and {} more", self.trace_dropped));
        }
        out
    }

    fn to_json(&self) -> serde_json::Value {
        let span = self.at.as_ref().map(span_json);
        let trace: Vec<serde_json::Value> =
            self.return_trace.iter().map(|s| span_json(&s.at)).collect();
        serde_json::json!({
            "kind": self.kind.as_str(),
            "trap": self.trap,
            "message": self.message,
            "lines": self.lines,
            "span": span,
            "return_trace": trace,
            "return_trace_dropped": self.trace_dropped,
        })
    }
}

/// The diagnostic span shape of a position (decision TL-4).
fn span_json(p: &Position) -> serde_json::Value {
    serde_json::json!({ "file": p.file, "start": { "line": p.line, "col": p.col } })
}

/// How one test ended.
#[derive(Debug)]
pub struct TestResult {
    pub name: String,
    /// The seed of the run reported: the first that failed, else the
    /// base seed (decision SD-1).
    pub seed: u64,
    /// The failed checks and the reason it stopped. Empty when it passed.
    pub failures: Vec<Failure>,
    /// A `t.forall` of the reported run failed: its seed line is printed
    /// even at seed 0, since the failing value came from the seed.
    pub generated: bool,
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
        // Seed 0 is the default run: its report needs no replay line,
        // unless a generated value failed.
        if !self.passed() && (self.seed != 0 || self.generated) {
            let _ = writeln!(
                out,
                "      seed {0}: replay with `agl test --seed {0}`",
                self.seed
            );
        }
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
            "seed": self.seed,
            "failures": self.failures.iter().map(Failure::to_json).collect::<Vec<_>>(),
        })
    }
}

/// The results of every test that ran, in order.
#[derive(Debug, Default)]
pub struct TestRun {
    pub results: Vec<TestResult>,
    /// How many `requires` clauses the run evaluated, outside spawned
    /// tasks: a clause a call proves is not (design 436).
    pub requires_checked: u64,
    /// How many integer range checks the run made, outside spawned tasks:
    /// an operation proved to fit makes none (design 437).
    pub overflow_checked: u64,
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
    let opts = Options {
        filter,
        limits,
        ..Options::default()
    };
    run_tests_in(prog, &opts, done)
}

/// What `agl test` runs, and how (DOC-SPEC 14).
#[derive(Clone, Debug)]
pub struct Options<'f> {
    /// Only the tests whose name contains it.
    pub filter: Option<&'f str>,
    pub limits: Limits,
    /// The tests of integration test files too (`--integration`).
    pub integration: bool,
    /// The seed of each test's simulated world (`--seed`, decision SD-2).
    pub seed: u64,
    /// How many further seeds each test runs under (`--explore`): `seed +
    /// 1` to `seed + explore`, stopping at its first failing run (SD-1).
    pub explore: u64,
}

impl Default for Options<'_> {
    fn default() -> Self {
        Options {
            filter: None,
            limits: Limits::DEFAULT,
            integration: false,
            seed: 0,
            explore: 0,
        }
    }
}

/// [`run_tests_with`] under `opts`.
pub fn run_tests_in(
    prog: &Program,
    opts: &Options<'_>,
    mut done: impl FnMut(&TestResult),
) -> TestRun {
    let mut interp = Interp::new(prog, opts.limits);
    // Constants are compile-time values (DOC-SPEC 5): evaluate them before
    // any test, so no test's limits pay for them, whichever runs first.
    interp.warm_constants();
    // Only the tests' clauses are counted.
    interp.requires_checked = 0;
    interp.overflow_checked = 0;
    let mut run = TestRun::default();
    let tests: Vec<&agl_ir::TestFn> = if opts.integration {
        prog.tests.iter().collect()
    } else {
        prog.unit_tests().collect()
    };
    for t in tests {
        if opts.filter.is_some_and(|f| !t.name.contains(f)) {
            continue;
        }
        let mut seed = opts.seed;
        let (mut failures, mut generated) = run_once(&mut interp, prog, t, seed);
        for k in 1..=opts.explore {
            if !failures.is_empty() {
                break;
            }
            seed = opts.seed.wrapping_add(k);
            (failures, generated) = run_once(&mut interp, prog, t, seed);
        }
        if failures.is_empty() {
            seed = opts.seed;
        }
        let result = TestResult {
            name: t.name.clone(),
            seed,
            failures,
            generated,
        };
        done(&result);
        run.results.push(result);
    }
    // The contract tests, after the source tests (decision TG-4), then the
    // law tests (design 438).
    for ct in prog.contract_tests.iter().chain(&prog.law_tests) {
        if opts.filter.is_some_and(|f| !ct.name.contains(f))
            || (ct.integration && !opts.integration)
        {
            continue;
        }
        let mut seed = opts.seed;
        let mut failures = run_contract_once(&mut interp, prog, ct, seed);
        for k in 1..=opts.explore {
            if !failures.is_empty() {
                break;
            }
            seed = opts.seed.wrapping_add(k);
            failures = run_contract_once(&mut interp, prog, ct, seed);
        }
        if failures.is_empty() {
            seed = opts.seed;
        }
        let result = TestResult {
            name: ct.name.clone(),
            seed,
            // A contract test's arguments come from the seed.
            generated: true,
            failures,
        };
        done(&result);
        run.results.push(result);
    }
    run.requires_checked = interp.requires_checked;
    run.overflow_checked = interp.overflow_checked;
    run
}

/// Runs contract test `ct` once under `seed`: its failures.
fn run_contract_once(
    interp: &mut Interp<'_>,
    prog: &Program,
    ct: &agl_ir::ContractTest,
    seed: u64,
) -> Vec<Failure> {
    let at = || Some(position(prog, ct.loc));
    let line = |kind, message, lines| Failure {
        kind,
        trap: None,
        message,
        lines,
        at: at(),
        return_trace: Vec::new(),
        trace_dropped: 0,
    };
    match interp.run_contract(ct, seed) {
        Ok(forall::Contracted::Passed) => Vec::new(),
        Ok(forall::Contracted::Failed(f, text)) => f
            .map(|f| stopped(prog, f))
            .into_iter()
            .chain(std::iter::once(line(FailureKind::Check, text, Vec::new())))
            .collect(),
        Ok(forall::Contracted::Discarded(text, clause)) => {
            vec![line(FailureKind::Generation, text, vec![clause])]
        }
        Ok(forall::Contracted::Overflowed(text)) => {
            vec![line(FailureKind::Generation, text, Vec::new())]
        }
        Err(f) => {
            // A trap while generating names what it interrupted after it.
            let (_, trailing) = reported(interp, prog);
            std::iter::once(stopped(prog, f)).chain(trailing).collect()
        }
    }
}

/// Runs test `func` once under `seed`: its failures, and whether a
/// `t.forall` failed.
fn run_once(
    interp: &mut Interp<'_>,
    prog: &Program,
    t: &agl_ir::TestFn,
    seed: u64,
) -> (Vec<Failure>, bool) {
    let outcome = interp.run_test(t.func, seed, t.integration);
    let generated = interp.world.forall_failed;
    let (mut failures, trailing) = reported(interp, prog);
    match outcome {
        Ok(v) => {
            if let Some(f) = returned_err(prog, &v) {
                failures.push(f);
            }
        }
        Err(f) => failures.push(stopped(prog, f)),
    }
    failures.extend(trailing);
    (failures, generated)
}

/// The run's reports as failures: those printed before its stop, and
/// those printed after it.
fn reported(interp: &mut Interp<'_>, prog: &Program) -> (Vec<Failure>, Vec<Failure>) {
    let (mut before, mut after) = (Vec::new(), Vec::new());
    for rep in std::mem::take(&mut interp.reports) {
        let mut lines = rep.lines.into_iter();
        let message = lines.next().unwrap_or_default();
        let f = Failure {
            kind: FailureKind::Check,
            trap: None,
            message,
            lines: lines.collect(),
            at: Some(position(prog, rep.loc)),
            return_trace: Vec::new(),
            trace_dropped: 0,
        };
        if rep.trails {
            after.push(f)
        } else {
            before.push(f)
        }
    }
    (before, after)
}

/// The failure of a test that returned `v`, when `v` is an `Err`: its
/// debug text and its return trace.
fn returned_err(prog: &Program, v: &value::Value) -> Option<Failure> {
    let value::Value::Data(d) = v else {
        return None;
    };
    if d.ty != prog.prelude.result || d.variant != Some(1) {
        return None;
    }
    let text = d
        .fields
        .first()
        .map(|e| value::debug(prog, e))
        .unwrap_or_default();
    let (return_trace, trace_dropped) = return_trace(prog, d);
    Some(Failure {
        kind: FailureKind::ReturnedErr,
        trap: None,
        message: format!("returned Err({text})"),
        lines: Vec::new(),
        at: None,
        return_trace,
        trace_dropped,
    })
}

/// The return trace an `Err` value `d` carries, origin first, and how
/// many later positions it dropped (DOC-SPEC 9).
fn return_trace(prog: &Program, d: &value::Data) -> (Vec<TraceSite>, u32) {
    match &d.trace {
        Some(t) => (
            t.sites()
                .iter()
                .map(|s| TraceSite {
                    at: position(prog, s.loc),
                    label: s.what.label(prog),
                })
                .collect(),
            t.dropped(),
        ),
        None => (Vec::new(), 0),
    }
}

/// How `agl run` ended: the exit status, and the report for standard
/// error, one line an entry (none when `main` returned `Ok`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunEnd {
    pub status: u8,
    pub lines: Vec<String>,
}

/// `agl run` (DOC-SPEC 3, 9, 14; design 586): calls `prog`'s `main` with
/// the real `Io` and `args` under `limits`, with no step budget (decision
/// AR-3). What the program prints and logs goes to the process as it
/// runs; how it ended is returned. For `Err`, status 1 and `error:` with
/// the error's `Show` text, then its return trace (AR-2). For a trap,
/// status 101 and the trap's line, then its call stack, innermost first
/// (AR-17); a deadlock is 101 too (AR-5). No `main` (AR-1), what is not
/// built, a failure of the process's own I/O and an internal error are 2.
pub fn run_main(prog: &Program, args: &[String], limits: Limits) -> RunEnd {
    run_main_in(prog, args, limits, world::World::real()).0
}

/// How `main` ended under a simulated `Io` (design 715): the exit status,
/// what it printed (`Console`), its standard error (`Log`'s lines, then
/// the report `agl run` would print), and its trace file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SimEnd {
    pub status: u8,
    pub stdout: String,
    pub stderr: String,
    pub trace: String,
    pub peaks: Peaks,
}

/// The most records of each kind a run held at once: what is live, not
/// how long the program ran, sets them (design 926, Part D).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Peaks {
    pub tasks: usize,
    pub groups: usize,
    pub scopes: usize,
    pub channels: usize,
    pub cells: usize,
    /// Streams, connections, listeners and foreign resources.
    pub resources: usize,
}

/// Calls `prog`'s `main` as [`run_main`] does, ending by the same rules,
/// but with a simulated `Io` seeded with `seed` (DOC-SPEC 11, 15; design
/// 715): the virtual clock from `EPOCH`, no environment, Linux on X64,
/// the scheduler's stream seeded with `seed`, and every draw recorded.
pub fn run_main_simulated(prog: &Program, args: &[String], limits: Limits, seed: u64) -> SimEnd {
    let (end, world) = run_main_in(prog, args, limits, world::World::new(seed));
    let lines = |ls: &mut dyn Iterator<Item = &String>| ls.map(|l| format!("{l}\n")).collect();
    SimEnd {
        status: end.status,
        stdout: lines(&mut world.printed.iter()),
        stderr: lines(&mut world.log.iter().chain(&end.lines)),
        trace: sched::Sched::trace_file(&world.sched.trace),
        peaks: Peaks {
            tasks: world.sched.tasks.peak(),
            groups: world.sched.groups.peak(),
            scopes: world.scopes.peak(),
            channels: world.sched.chans.peak(),
            cells: world.sched.cells.peak(),
            resources: world.res.peak(),
        },
    }
}

/// [`run_main`] in `world`: how it ended, and the world as it left it.
fn run_main_in(
    prog: &Program,
    args: &[String],
    limits: Limits,
    world: world::World,
) -> (RunEnd, world::World) {
    let Some(main) = prog.main else {
        let end = RunEnd {
            status: 2,
            lines: vec!["agl: no `pub fn main` in the root module".to_string()],
        };
        return (end, world);
    };
    let limits = Limits {
        test_steps: u64::MAX,
        ..limits
    };
    let mut interp = Interp::new(prog, limits);
    interp.warm_constants();
    let args = args.iter().map(|a| value::Value::string(a)).collect();
    let ran = interp.run_main(main, args, world);
    let world = std::mem::take(&mut interp.world);
    let (failure, status) = match ran {
        Ok((_, None)) => {
            let end = RunEnd {
                status: 0,
                lines: Vec::new(),
            };
            return (end, world);
        }
        Ok((v, Some(text))) => {
            let (return_trace, trace_dropped) = match &v {
                value::Value::Data(d) => return_trace(prog, d),
                _ => (Vec::new(), 0),
            };
            let f = Failure {
                kind: FailureKind::ReturnedErr,
                trap: None,
                message: format!("error: {text}"),
                lines: Vec::new(),
                at: None,
                return_trace,
                trace_dropped,
            };
            (f, 1)
        }
        Err(f) => main_stopped(prog, f),
    };
    let end = RunEnd {
        status,
        lines: failure.text(),
    };
    (end, world)
}

/// The report and exit status of a `main` that stopped with `f`: 101 for
/// a trap or a deadlock, else 2.
fn main_stopped(prog: &Program, mut f: eval::Failure) -> (Failure, u8) {
    let trace = match (&f.stop, f.loc) {
        (Stop::Trap(..), Some(at)) => f.place(prog, at).trace,
        _ => Vec::new(),
    };
    // The process's own I/O failed: no place in the program.
    if matches!(f.stop, Stop::Host(_)) {
        f.loc = None;
    }
    let mut failure = stopped(prog, f);
    failure.lines.extend(trace);
    let status = match failure.kind {
        FailureKind::Trap | FailureKind::Deadlock => 101,
        _ => 2,
    };
    (failure, status)
}

/// What a test, or `main`, that stopped with `f` failed with. A trap
/// raised again is at its own place: a location that is no position goes
/// before the message as it is (decision TR-12).
fn stopped(prog: &Program, f: eval::Failure) -> Failure {
    let mut lines = Vec::new();
    let (kind, trap, message) = match f.stop {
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
        Stop::Steps { budget, who } => {
            lines.push(format!("{who} was running"));
            (
                FailureKind::Steps,
                None,
                format!("did not finish within {budget} evaluation steps"),
            )
        }
        Stop::NoStandIn(what) => (FailureKind::NoStandIn, None, what),
        Stop::Misuse(what) => (FailureKind::Misuse, None, what),
        Stop::Generation(what) => (FailureKind::Generation, None, what),
        Stop::Host(what) => (FailureKind::Internal, None, format!("agl: {what}")),
        Stop::Killed => (
            FailureKind::Internal,
            None,
            "internal error: a killed task's stop reached the test".into(),
        ),
        Stop::Faulted | Stop::Cycle(_) | Stop::Unfinished | Stop::ForeignConst(_) => (
            FailureKind::Internal,
            None,
            "internal error: a stop of the constant evaluator in a test".into(),
        ),
    };
    let (at, message) = match f.raised {
        Some(place) => match Position::read(&place.location) {
            Some(p) => (Some(p), message),
            None => (None, format!("{}: {message}", place.location)),
        },
        None => (f.loc.map(|l| position(prog, l)), message),
    };
    Failure {
        kind,
        trap,
        message,
        lines,
        at,
        return_trace: Vec::new(),
        trace_dropped: 0,
    }
}

/// The call stack of a trap raised at `loc` with the call sites `stack`
/// open, outermost first, as `Trap.trace` holds it: innermost first,
/// where the trap was raised, then the call site of each frame out to the
/// test or `main` (DOC-SPEC 9; decision TR-6).
pub(crate) fn trap_trace(prog: &Program, loc: Loc, stack: &[Loc]) -> Vec<String> {
    std::iter::once(loc)
        .chain(stack.iter().rev().copied())
        .map(|l| position_text(prog, l))
        .collect()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_location_is_a_position_only_as_one_is_written() {
        let read = |t: &str| Position::read(t).map(|p| (p.file, p.line, p.col));
        assert_eq!(read("src/a.agl:7:3"), Some(("src/a.agl".into(), 7, 3)));
        assert_eq!(read("a:b:7:3"), Some(("a:b".into(), 7, 3)));
        for t in [
            "",
            "the ledger",
            "a.agl:7",
            ":7:3",
            "a.agl:0:3",
            "a.agl:07:3",
            "a.agl:+7:3",
            "a.agl:7:3 ",
            "a.agl:7:4294967296",
        ] {
            assert_eq!(read(t), None, "{t}");
        }
    }
}
