//! Tests run compiled (design 866, BK-101): every `conformance/test/`
//! case and every G1 task's reference solution, `g1/tasks/*/agl`, with its
//! tests built into one executable (`driver::emit_tests`) and run one test
//! a process. Each test's outcome, its failed checks and how it ended, must
//! equal what `agl_interp::run_tests` gives in-process. Only
//! `Program::unit_tests` are compared, test functions and doc
//! examples; contract and law tests are left out on both sides (BK-101).
//! The report text is never compared.
//!
//! An interpreter outcome other than a check, `t.fail`, a returned `Err`,
//! a trap or a deadlock is a difference, and so is a compiled run off the
//! protocol: a timeout, a signal, another status or a missing `end` line.
//!
//! `conformance/test/build-skip` and `g1/build-skip` list, one
//! `name #issue reason` a line, the roots the build refuses (BK-102): each
//! must be refused with `is not compiled yet` in a line holding its
//! reason's text, else the skip is stale, and one that builds fails the
//! test. A root that builds and differs is a miscompile, never listed,
//! but for one whose reason is `limit <what>` (BK-107): its test depends
//! on a limit the build does not enforce, an interpreter `Steps` or a
//! package's heap limit, and it is neither built nor run. A
//! root that does not check fails too, but for the conformance roots
//! [`NOT_CHECKING`] names; an unfiltered suite must compare some test.
//! clang (`$AGL_CLANG`, else `clang`) must be present: without it the test
//! fails rather than skips (BK-8). `AGL_TEST_BUILD_FILTER` keeps only the
//! roots whose name contains it. With `AGL_TEST_REUSE` a root whose module is
//! unchanged is compared by what it printed before ([`reuse`]).

// reason: a test harness; a failed setup step should stop the test.
#![allow(clippy::panic, clippy::expect_used, clippy::unwrap_used)]

// reason: the TLS server and scratch copies are for the run suites.
#[path = "common/alone.rs"]
mod alone;
#[allow(dead_code)]
mod common;
#[path = "common/reuse.rs"]
mod reuse;
#[path = "common/shard.rs"]
mod shard;

use alone::alone;
use common::{DEADLINE, output_within};
use shard::{Shard, shards};
use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

use agl::driver;
use agl_interp::{FailureKind, Limits, TestResult};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// How a test ended, in both modes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    Ok,
    Checks,
    Fail,
    ReturnedErr,
    Trap,
}

/// A test's outcome: its failed checks and how it ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Outcome {
    checks: usize,
    end: End,
}

impl fmt::Display for Outcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let end = match self.end {
            End::Ok => "ok",
            End::Checks => "checks",
            End::Fail => "fail",
            End::ReturnedErr => "returned-err",
            End::Trap => "trap",
        };
        write!(f, "{} failed check(s), end {end}", self.checks)
    }
}

/// The interpreter's outcome of `r`, or what it ended with outside the
/// protocol.
fn interpreted(r: &TestResult) -> Result<Outcome, String> {
    let checks = r
        .failures
        .iter()
        .filter(|f| f.kind == FailureKind::Check)
        .count();
    let mut end = if checks > 0 { End::Checks } else { End::Ok };
    for f in r.failures.iter().filter(|f| f.kind != FailureKind::Check) {
        end = match f.kind {
            FailureKind::Fail => End::Fail,
            FailureKind::ReturnedErr => End::ReturnedErr,
            FailureKind::Trap | FailureKind::Deadlock => End::Trap,
            other => return Err(format!("the interpreter ended `{}`", other.as_str())),
        };
    }
    Ok(Outcome { checks, end })
}

/// The compiled outcome of a run, or how it left the protocol.
fn compiled(out: &Output) -> Result<Outcome, String> {
    let text = String::from_utf8_lossy(&out.stdout);
    let mut checks = 0;
    let mut end = None;
    for line in text.lines() {
        if end.is_some() {
            return Err(format!("stdout goes on after its `end` line: `{line}`"));
        }
        end = match line {
            "check" => {
                checks += 1;
                None
            }
            "end ok" => Some(End::Ok),
            "end checks" => Some(End::Checks),
            "end fail" => Some(End::Fail),
            "end returned-err" => Some(End::ReturnedErr),
            other => return Err(format!("stdout line `{other}` is off the protocol")),
        };
    }
    let end = match (out.status.code(), end) {
        (Some(0), Some(End::Ok)) => End::Ok,
        (Some(1), Some(e)) if e != End::Ok => e,
        (Some(101), None) => End::Trap,
        (code, e) => {
            return Err(format!(
                "status {code:?} with end {e:?}; stderr: {}",
                String::from_utf8_lossy(&out.stderr).trim_end()
            ));
        }
    };
    Ok(Outcome { checks, end })
}

/// `path`'s `name #issue reason` lines, each name to its reason; a line
/// naming no issue or no reason is a failure.
fn skip_list(path: &Path, failures: &mut Vec<String>) -> HashMap<String, String> {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let mut out = HashMap::new();
    for l in text
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
    {
        let (name, why) = l.split_once(' ').unwrap_or((l, ""));
        let (issue, reason) = why.split_once(' ').unwrap_or((why, ""));
        let numbered = issue.len() > 1
            && issue.starts_with('#')
            && issue.bytes().skip(1).all(|b| b.is_ascii_digit());
        if !numbered {
            failures.push(format!("{}: `{l}` names no `#issue`", path.display()));
        }
        if reason.trim().is_empty() {
            failures.push(format!(
                "{}: `{l}` gives no reason after its issue",
                path.display()
            ));
        }
        if limit(reason.trim()) == Some("") {
            failures.push(format!(
                "{}: `{l}` names no limit after `limit`",
                path.display()
            ));
        }
        out.insert(name.to_string(), reason.trim().to_string());
    }
    out
}

/// The limit a skip `reason` of the form `limit <what>` names (BK-107),
/// or `None` for a refusal's reason.
fn limit(reason: &str) -> Option<&str> {
    match reason.strip_prefix("limit") {
        Some(rest) if rest.is_empty() || rest.starts_with(' ') => Some(rest.trim()),
        _ => None,
    }
}

/// The `conformance/test/` roots that do not check, so run no test in
/// either mode, each with why. Any other root that does not load is a
/// failure, and so is one listed here that loads.
const NOT_CHECKING: [(&str, &str); 4] = [
    ("1004-package-does-not-check", "its source has a type error"),
    (
        "1063-dependency-fails-check",
        "a path dependency does not check",
    ),
    (
        "1064-dependency-foreign-without-grant",
        "a dependency's foreign function has no grant",
    ),
    (
        "1067-non-canonical-with-type-error",
        "its source has a type error",
    ),
];

/// What is wrong with root `name` having loaded or not, when `unchecked`
/// says it is listed as not checking.
fn judge_load(name: &str, loaded: bool, unchecked: bool) -> Option<String> {
    match (loaded, unchecked) {
        (true, true) => Some(format!("{name}: listed as not checking, but it checks")),
        (false, false) => Some(format!("{name}: it does not check")),
        _ => None,
    }
}

/// Whether root `name`'s tests run after its build gave `built`, when
/// `listed` is its build-skip reason; else what is wrong. A listed root
/// must be refused with `is not compiled yet` and its reason's text.
fn judge_build(
    name: &str,
    built: Result<(), String>,
    listed: Option<&str>,
) -> Result<bool, String> {
    match (built, listed) {
        (Ok(()), None) => Ok(true),
        (Ok(()), Some(_)) => Err(format!("{name}: listed in build-skip, but it builds")),
        (Err(line), Some(reason)) if line.contains("is not compiled yet") => {
            if line.contains(reason) {
                Ok(false)
            } else {
                Err(format!(
                    "{name}: stale skip: the build refuses with `{line}`, but build-skip says `{reason}`"
                ))
            }
        }
        (Err(line), _) => Err(format!("{name}: the build failed: {line}")),
    }
}

/// Builds the root `dir`, named `name`, runs each test compiled and
/// compares it with the interpreter, or checks the build refuses it with
/// `listed`, its build-skip reason; what is wrong. `unchecked` says the
/// root is listed as not checking.
fn check(
    dir: &Path,
    name: &str,
    exe: &Path,
    listed: Option<&str>,
    unchecked: bool,
    ran: &AtomicUsize,
    store: &reuse::Store,
) -> Vec<String> {
    if listed.and_then(limit).is_some() {
        // A limit the build does not enforce: neither built nor run.
        return Vec::new();
    }
    let loaded = driver::load(dir, driver::Checks::All);
    if let Some(wrong) = judge_load(name, loaded.is_ok(), unchecked) {
        return vec![wrong];
    }
    let Ok((_, prog)) = loaded else {
        // A package that does not check runs no test in either mode.
        return match listed {
            Some(_) => vec![format!(
                "{name}: listed in build-skip, but it does not check"
            )],
            None => Vec::new(),
        };
    };
    let tests: Vec<&agl_ir::TestFn> = prog.unit_tests().collect();
    let ll = driver::emit_tests(&prog, driver::options(Limits::DEFAULT));
    let kept = ll
        .as_ref()
        .ok()
        .map(|ll| store.kept(&[ll.as_bytes(), include_bytes!("test_build_suite.rs")]));
    let before = kept.as_ref().and_then(|k| k.read(3 * tests.len()));
    let built = ll.and_then(|ll| match before {
        Some(_) => Ok(()),
        None => driver::link_module(&ll, exe, driver::Level::Plain),
    });
    match judge_build(name, built, listed) {
        Ok(true) => {}
        Ok(false) => return Vec::new(),
        Err(wrong) => return vec![wrong],
    }
    // After the build: a root it refuses has nothing to compare, and its
    // tests may be slow, as the package's own limits do not apply here.
    let run = agl_interp::run_tests(&prog, None);
    let mut failures = Vec::new();
    let mut now = reuse::Run::new();
    for (i, t) in tests.iter().enumerate() {
        // The tests run first, in order (decision TG-4).
        let Some(r) = run.results.get(i).filter(|r| r.name == t.name) else {
            failures.push(format!("{name}: {}: no interpreter result", t.name));
            continue;
        };
        ran.fetch_add(1, Ordering::Relaxed);
        let out = match &before {
            Some(run) => run.get(3 * i..3 * i + 3).and_then(reuse::output),
            None => {
                let mut cmd = Command::new(exe);
                cmd.arg(i.to_string())
                    .current_dir(dir)
                    .env_clear()
                    .env("PATH", std::env::var_os("PATH").unwrap_or_default());
                output_within(cmd, None)
            }
        };
        now.extend(out.iter().flat_map(reuse::parts));
        let got = match out {
            Some(out) => compiled(&out),
            None => Err(format!("ran past {DEADLINE:?}")),
        };
        let want = interpreted(r);
        if got.is_err() || want.is_err() || got != want {
            let show = |o: &Result<Outcome, String>| match o {
                Ok(o) => o.to_string(),
                Err(e) => e.clone(),
            };
            failures.push(format!(
                "{name}: {}: agl test gives {}; the build gives {}",
                t.name,
                show(&want),
                show(&got)
            ));
        }
    }
    let _ = std::fs::remove_file(exe);
    match (kept, before, failures.is_empty()) {
        (Some(kept), None, true) => kept.keep(&now),
        // No failure rests on what was kept: build it again.
        (Some(kept), Some(_), false) => {
            kept.forget();
            return check(dir, name, exe, listed, unchecked, ran, store);
        }
        _ => {}
    }
    failures
}

/// Checks `shard`'s part of the roots `<parent>/<name>/<sub>` against the
/// skip list at `skip`, and the roots named in `unchecked` as not checking.
/// The first shard checks the lists themselves. Unfiltered, a shard that
/// compared no test fails.
fn suite(
    parent: &Path,
    sub: &str,
    skip: &Path,
    unchecked: &[(&str, &str)],
    suite: &str,
    shard: Shard,
) {
    let _turn = alone();
    let clang = std::env::var("AGL_CLANG").unwrap_or_else(|_| "clang".into());
    let present = Command::new(&clang)
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    assert!(
        present,
        "`{clang} --version` failed: the compiled mode needs clang (BK-8)"
    );
    let mut failures = Vec::new();
    let listed = skip_list(skip, &mut failures);
    let filter = std::env::var("AGL_TEST_BUILD_FILTER").unwrap_or_default();
    let mut roots: Vec<(String, PathBuf)> = std::fs::read_dir(parent)
        .unwrap()
        .flatten()
        .map(|e| {
            (
                e.file_name().to_string_lossy().into_owned(),
                e.path().join(sub),
            )
        })
        .filter(|(_, p)| p.join("agl.toml").is_file())
        .collect();
    roots.sort();
    assert!(!roots.is_empty(), "no roots under {}", parent.display());
    if shard.n != 0 {
        // What the lists themselves have wrong is the first shard's to say.
        failures.clear();
    }
    for name in listed.keys().filter(|_| shard.n == 0) {
        if !roots.iter().any(|(n, _)| n == name) {
            failures.push(format!("{}: no root `{name}`", skip.display()));
        }
    }
    for (name, _) in unchecked.iter().filter(|_| shard.n == 0) {
        if !roots.iter().any(|(n, _)| n == name) {
            failures.push(format!("NOT_CHECKING: no root `{name}`"));
        }
    }
    roots.retain(|(n, _)| n.contains(&filter));
    let out_dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(suite);
    std::fs::create_dir_all(&out_dir).unwrap();
    let ran = AtomicUsize::new(0);
    let store = reuse::Store::from_env();
    // Lowering and the evaluator recurse: the stack `agl` gives them.
    std::thread::scope(|s| {
        std::thread::Builder::new()
            .stack_size(agl_interp::STACK_SIZE)
            .spawn_scoped(s, || {
                for (name, dir) in shard.take(roots) {
                    let exe = out_dir.join(&name);
                    let skip = listed.get(&name).map(String::as_str);
                    let not_checking = unchecked.iter().any(|(n, _)| *n == name);
                    let got = std::panic::catch_unwind(|| {
                        check(&dir, &name, &exe, skip, not_checking, &ran, &store)
                    })
                    .unwrap_or_else(|_| vec![format!("{name}: panicked")]);
                    failures.extend(got);
                }
            })
            .unwrap();
    });
    failures.sort();
    let ran = ran.into_inner();
    eprintln!("{suite}: {ran} tests compared");
    if filter.is_empty() && ran == 0 {
        failures.push(format!("{suite}: no test was compared"));
    }
    assert!(
        failures.is_empty(),
        "{} compiled test failures:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

shards!(conformance_tests_run_compiled:
    conformance_tests_run_compiled_1 conformance_tests_run_compiled_2
    conformance_tests_run_compiled_3 conformance_tests_run_compiled_4
    conformance_tests_run_compiled_5 conformance_tests_run_compiled_6
    conformance_tests_run_compiled_7 conformance_tests_run_compiled_8
);

fn conformance_tests_run_compiled(shard: Shard) {
    let root = repo().join("conformance/test");
    suite(
        &root,
        ".",
        &root.join("build-skip"),
        &NOT_CHECKING,
        "test_build_suite",
        shard,
    );
}

/// Every G1 reference solution checks.
#[test]
fn g1_tasks_run_compiled() {
    let g1 = repo().join("g1");
    suite(
        &g1.join("tasks"),
        "agl",
        &g1.join("build-skip"),
        &[],
        "test_build_suite_g1",
        Shard { n: 0, of: 1 },
    );
}

/// The rejecting case runs each of its ten tests compiled, so a suite
/// that compared nothing cannot pass for one that agreed. So does its kept
/// run, the second time.
#[test]
fn each_test_of_a_root_runs_compiled() {
    let _turn = alone();
    let case = repo().join("conformance/test/1068-compiled-test-failures");
    let out_dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("test_build_one");
    std::fs::create_dir_all(&out_dir).unwrap();
    let ran = AtomicUsize::new(0);
    let exe = out_dir.join("1068");
    let store = reuse::Store::empty(&out_dir.join("runs"));
    for total in [10, 20] {
        let failures = std::thread::scope(|s| {
            std::thread::Builder::new()
                .stack_size(agl_interp::STACK_SIZE)
                .spawn_scoped(s, || check(&case, "1068", &exe, None, false, &ran, &store))
                .unwrap()
                .join()
                .unwrap()
        });
        assert_eq!(failures, Vec::<String>::new());
        assert_eq!(ran.load(Ordering::Relaxed), total);
    }
    assert_eq!(store.log(), ["built", "reused"]);
}

/// A listed root passes only when refused with its reason's text, so a
/// skip line goes stale loudly.
#[test]
fn a_skip_line_must_name_the_refusal() {
    let refused = |what: &str| Err(format!("src/a.agl:1:1: {what} is not compiled yet (#1)"));
    assert_eq!(judge_build("r", Ok(()), None), Ok(true));
    assert_eq!(
        judge_build("r", refused("`t.io`"), Some("`t.io`")),
        Ok(false)
    );
    let stale = judge_build("r", refused("`Int.parse`"), Some("`t.io`")).unwrap_err();
    assert!(
        stale.contains("stale skip") && stale.contains("`Int.parse`") && stale.contains("`t.io`"),
        "{stale}"
    );
    assert!(
        judge_build("r", Ok(()), Some("`t.io`")).is_err(),
        "it builds"
    );
    assert!(
        judge_build("r", refused("`t.io`"), None).is_err(),
        "unlisted"
    );
    assert!(
        judge_build("r", Err("clang failed".into()), Some("clang")).is_err(),
        "not a refusal"
    );
}

/// Only a reason that starts with the word `limit` is the limit form
/// (BK-107); a refusal's reason is not.
#[test]
fn a_limit_line_names_its_limit() {
    assert_eq!(limit("limit the step budget"), Some("the step budget"));
    assert_eq!(limit("limit"), Some(""));
    assert_eq!(limit("`t.io`"), None);
    assert_eq!(limit("limits of `Int`"), None);
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("test_build_limit");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("build-skip");
    std::fs::write(&path, "a #1 limit steps\nb #2 limit\n").unwrap();
    let mut failures = Vec::new();
    let listed = skip_list(&path, &mut failures);
    assert_eq!(listed.get("a").map(String::as_str), Some("limit steps"));
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(failures[0].contains("names no limit"), "{failures:?}");
}

/// A root that does not check fails unless listed, and a listed one that
/// checks fails too.
#[test]
fn a_root_that_does_not_check_must_be_listed() {
    assert_eq!(judge_load("r", true, false), None);
    assert_eq!(judge_load("r", false, true), None);
    assert!(judge_load("r", false, false).is_some());
    assert!(judge_load("r", true, true).is_some());
}

#[test]
fn an_outcome_off_the_protocol_is_a_difference() {
    use std::os::unix::process::ExitStatusExt;
    let out = |code: i32, stdout: &str| Output {
        status: std::process::ExitStatus::from_raw(code << 8),
        stdout: stdout.as_bytes().to_vec(),
        stderr: Vec::new(),
    };
    assert_eq!(
        compiled(&out(1, "check\ncheck\nend fail\n")),
        Ok(Outcome {
            checks: 2,
            end: End::Fail
        })
    );
    assert_eq!(
        compiled(&out(101, "check\n")),
        Ok(Outcome {
            checks: 1,
            end: End::Trap
        })
    );
    assert!(compiled(&out(0, "")).is_err(), "no end line");
    assert!(compiled(&out(1, "end ok\n")).is_err(), "ok with status 1");
    assert!(
        compiled(&out(101, "end fail\n")).is_err(),
        "a trap with an end"
    );
    assert!(compiled(&out(2, "")).is_err(), "another status");
    assert!(
        compiled(&out(0, "end ok\nhello\n")).is_err(),
        "after the end"
    );
}
