//! The compiled mode of `conformance/agl-run/` (DOC-SPEC 15: every `run`
//! case executes in the interpreter and in the compiled build; design
//! 707, BK-9). For each case `agl build` runs in its directory. A build
//! that fails must print what `agl run` printed and stop with its status
//! (its `stdout` file must be empty); a build that succeeds is run with the
//! case's `args`, `env` and standard input (`stdin` or `stdin-hold`, as
//! `run_suite` gives them; AR-21; with a `stdin-closed` file, descriptor 0
//! closed, AR-50), and its stdout, stderr and status must
//! equal the case's files, which `agl run` blessed. This test never writes
//! them.
//!
//! A case with a `tls` file gets the loopback TLS server's variables before
//! its `env` lines, as `run_suite` gives them (AR-67, [`common::tls`]):
//! the test root by `SSL_CERT_FILE`, or by `SSL_CERT_DIR` when the file
//! reads `cert-dir`. Where the compiled mode differs on purpose, `https`
//! (AR-63) or the order of tasks (BK-111), `compiled-stdout` and
//! `compiled-stderr` stand in for `stdout` and `stderr`; [`compiled_files`]
//! says which cases may have them.
//!
//! `conformance/agl-run/build-skip` lists, one `name reason` a line, the
//! cases the build refuses: each must stop with status 2 and `is not
//! compiled yet`, and one that builds fails the test, so the list cannot go
//! stale. A listed case with a `build-stderr` file must print exactly
//! that; an unlisted case must have none. clang (`$AGL_CLANG`, else `clang`) must be present: without it
//! the test fails rather than skips (BK-8).
//!
//! A program has as many workers as the machine has cores, so what a case shows
//! would depend on the machine. The suite gives it one worker, unless its `env`
//! says how many: a number, or `AGL_WORKERS=` with nothing after it, which the
//! runtime ignores, so that the case shows what a program does by default. A
//! case that may start tasks also runs on four workers, and there under three
//! seeds of `AGL_RT_STRESS` ([`on_four_workers`]).
//!
//! The cases of [`RELEASE`] are also built with `agl build --release` and
//! held to the same files, for a release prints and traps as a plain build
//! does but for the checks it leaves out (BK-140, design 956). Where those or
//! a refusal make it differ, a case has a `release-status` file, and
//! `release-stdout` and `release-stderr` files unless that stream is empty:
//! what the program of the release prints and exits with, or, when the release
//! is refused, what the build does.
//!
//! The cases are split over `build_suite_1` and on, but for those that use
//! the host's network: `build_suite_net` runs them one at a time, since some
//! listen again on a port they have just let go, which another case
//! listening on port 0 could be given.

// reason: a test harness; a failed setup step should stop the test.
#![allow(clippy::panic, clippy::expect_used, clippy::unwrap_used)]

mod common;
#[path = "common/shard.rs"]
mod shard;

use common::counts::count_failure;
use common::{DEADLINE, Scratch, output_within};
use shard::{Shard, shards};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/agl-run")
}

fn skip_list() -> HashMap<String, String> {
    let text = std::fs::read_to_string(root().join("build-skip")).unwrap_or_default();
    text.lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .map(|l| {
            let (name, why) = l.split_once(' ').unwrap_or((l, ""));
            (name.to_string(), why.trim().to_string())
        })
        .collect()
}

/// The command for a case's environment: only `env`'s pairs, `PATH` and
/// `keep`, as `run_suite` gives `agl run`.
fn with_env(mut cmd: Command, case: &Path, name: &str, keep: &[&str]) -> Command {
    let env = std::fs::read_to_string(case.join("env")).unwrap_or_default();
    cmd.current_dir(case).env_clear().stdin(Stdio::null());
    for key in std::iter::once(&"PATH").chain(keep) {
        if let Some(v) = std::env::var_os(key) {
            cmd.env(key, v);
        }
    }
    common::tls_env(&mut cmd, case);
    for line in env.lines().filter(|l| !l.is_empty()) {
        let (k, v) = line
            .split_once('=')
            .unwrap_or_else(|| panic!("{name}/env: `{line}` is not K=V"));
        cmd.env(k, v);
    }
    cmd
}

/// The command that runs `prog` for `case`: `prog` itself, or, with a
/// `stdin-closed` file, `prog` through `sh` with descriptor 0 closed, as
/// `run_suite` runs `agl run` (AR-50). Arguments added later reach `prog`
/// either way.
fn program(case: &Path, prog: &Path) -> Command {
    if !case.join("stdin-closed").exists() {
        return Command::new(prog);
    }
    let mut cmd = Command::new("/bin/sh");
    cmd.arg("-c").arg(r#"exec "$0" "$@" <&-"#).arg(prog);
    cmd
}

/// What is wrong with the `compiled-*` files of `case` (AR-68, BK-113): one
/// that stands in for `stdout` or `stderr` needs a `tls` file, or a
/// `compiled-why` file whose one line says why the modes differ, and is not
/// equal to the file it stands in for; the status is the same in both modes.
fn compiled_files(case: &Path) -> Vec<String> {
    let read = |f: &str| std::fs::read_to_string(case.join(f)).ok();
    let why = read("compiled-why");
    let mut wrong = Vec::new();
    if case.join("compiled-status").exists() {
        wrong.push(
            "has `compiled-status`, but a case's status is the same in both modes (AR-68)".into(),
        );
    }
    let mut differs = false;
    for file in ["stdout", "stderr"] {
        let Some(compiled) = read(&format!("compiled-{file}")) else {
            continue;
        };
        differs = true;
        if why.is_none() && !case.join("tls").exists() {
            wrong.push(format!(
                "has `compiled-{file}` but no `tls` or `compiled-why` file (BK-113)"
            ));
        }
        if compiled == read(file).unwrap_or_default() {
            wrong.push(format!("`compiled-{file}` equals `{file}` (AR-68)"));
        }
    }
    if let Some(why) = why {
        if why.lines().count() != 1 || why.trim().is_empty() {
            wrong.push("`compiled-why` is not one line that says why (BK-113)".into());
        }
        if !differs {
            wrong.push(
                "has `compiled-why` but no `compiled-stdout` or `compiled-stderr` (BK-113)".into(),
            );
        }
    }
    wrong
}

#[test]
fn a_compiled_output_needs_a_reason_and_a_reason_an_output() {
    let case = Path::new(env!("CARGO_TARGET_TMPDIR")).join("compiled-files");
    let judge = |files: &[(&str, &str)]| {
        let _ = std::fs::remove_dir_all(&case);
        std::fs::create_dir_all(&case).unwrap();
        for (name, text) in [("stdout", "a\n"), ("stderr", "")].iter().chain(files) {
            std::fs::write(case.join(name), text).unwrap();
        }
        compiled_files(&case)
    };
    let (out, why) = (("compiled-stdout", "b\n"), ("compiled-why", "order\n"));
    let none: [&str; 0] = [];
    assert_eq!(judge(&[]), none);
    assert_eq!(judge(&[out, why]), none);
    assert_eq!(judge(&[out, ("tls", "")]), none);
    assert_eq!(judge(&[("compiled-stderr", "e\n"), why]), none);
    for (files, want) in [
        (&[out][..], "no `tls` or `compiled-why`"),
        (&[why], "no `compiled-stdout`"),
        (&[out, ("compiled-why", "")], "not one line"),
        (&[out, ("compiled-why", " \n")], "not one line"),
        (&[out, ("compiled-why", "a\nb\n")], "not one line"),
        (&[("compiled-stdout", "a\n"), why], "equals `stdout`"),
        (&[("compiled-status", "1\n")], "same in both modes"),
    ] {
        let got = judge(files);
        assert!(got.len() == 1 && got[0].contains(want), "{want}: {got:?}");
    }
}

/// A run is refused for a file system block that nothing gave back
/// (#813), for a count error, told as the program told it, and for a file
/// with neither count.
#[test]
fn a_run_with_a_wrong_count_fails() {
    use std::os::unix::process::ExitStatusExt;
    let stats = Path::new(env!("CARGO_TARGET_TMPDIR")).join("wrong-count.stats");
    let judge = |code: i32, stderr: &str, text: &str, want: &str| {
        std::fs::write(&stats, text).unwrap();
        let ran = Output {
            status: std::process::ExitStatus::from_raw(code << 8),
            stdout: Vec::new(),
            stderr: stderr.into(),
        };
        count_failure(&ran, &stats, want)
    };
    let good = "live 0\nviews-peak 1\nfs-live 0\n";
    assert_eq!(judge(0, "", good, "views-peak 1\n"), None);
    assert!(judge(0, "", good, "views-peak 2\n").is_some());
    assert!(judge(0, "", "live 0\nfs-live 1\n", "").is_some());
    assert!(judge(101, "trap\n", "live 0\nfs-live 1\n", "").is_some());
    assert!(judge(0, "", "live 1\nfs-live 0\n", "").is_some());
    assert!(judge(0, "", "live 0\n", "").is_some());
    let line = "agl: count error: `main` ended with 1 value not released";
    assert_eq!(
        judge(3, &format!("trap\n{line}\n"), "", ""),
        Some(line.into())
    );
}

shards!(build_suite:
    build_suite_1 build_suite_2 build_suite_3 build_suite_4
    build_suite_5 build_suite_6 build_suite_7 build_suite_8
);

#[test]
fn build_suite_net() {
    let (net, _) = cases();
    assert!(!net.is_empty(), "no case uses the host's network");
    let failures = check_all(&net);
    report(&failures);
}

/// The cases that can use the host's network, by what they import, and the
/// others, each sorted.
fn cases() -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut all: Vec<PathBuf> = std::fs::read_dir(root())
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    all.sort();
    all.into_iter().partition(|p| {
        let main = std::fs::read_to_string(p.join("src/main.agl")).unwrap_or_default();
        p.join("tls").exists()
            || main.contains("import std.net")
            || main.contains("import std.http")
    })
}

fn build_suite(shard: Shard) {
    let (net, others) = cases();
    let mut failures = Vec::new();
    if shard.n == 0 {
        for name in skip_list().keys() {
            if !net
                .iter()
                .chain(&others)
                .any(|c| c.file_name().is_some_and(|n| n == name.as_str()))
            {
                failures.push(format!("build-skip: no case `{name}`"));
            }
        }
    }
    let mine = shard.take(others);
    assert!(!mine.is_empty(), "no cases in shard {}", shard.n);
    failures.extend(check_all(&mine));
    if only_tasks() {
        return report(&failures);
    }
    let naive = NAIVE.iter().map(|name| (*name, Mode::Naive));
    let release = RELEASE.iter().map(|name| (*name, Mode::Release));
    let units = UNITS.iter().map(|name| (*name, Mode::Units));
    let skip = skip_list();
    for (name, mode) in shard.take(naive.chain(release).chain(units).collect()) {
        check(
            &root().join(name),
            &format!("{name} ({mode:?})"),
            &out_dir(),
            skip.get(name),
            mode,
            &mut failures,
        );
    }
    report(&failures);
}

/// Where the built programs go, each named for its case.
fn out_dir() -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("build_suite");
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Builds and runs each of `cases`; what is wrong.
fn check_all(cases: &[PathBuf]) -> Vec<String> {
    let clang = std::env::var("AGL_CLANG").unwrap_or_else(|_| "clang".into());
    let present = Command::new(&clang)
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    assert!(
        present,
        "`{clang} --version` failed: the compiled mode needs clang (BK-8)"
    );
    let skip = skip_list();
    let out_dir = out_dir();
    let mut failures = Vec::new();
    for case in cases {
        if only_tasks() && !runs_on_several(case) {
            continue;
        }
        let name = case.file_name().unwrap().to_string_lossy().into_owned();
        check(
            case,
            &name,
            &out_dir,
            skip.get(&name),
            Mode::Plain,
            &mut failures,
        );
    }
    failures
}

fn report(failures: &[String]) {
    assert!(
        failures.is_empty(),
        "{} compiled agl-run failures:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// The cases also built with `AGL_BUILD_NAIVE_COUNTS=1`, the ownership
/// pass off (design 714): the same output and nothing live at exit.
const NAIVE: [&str; 4] = [
    "0032-build-release-every-exit",
    "0035-build-borrowed-slots",
    "0037-build-counted-strings",
    "0038-build-made-parts-held-past-try",
];

/// The cases also built with `AGL_BUILD_SPLIT_FROM=0`, in several units
/// (BK-162), as only a large program is otherwise: generic code, collections
/// and their helpers, each way out of a function, tasks, a package's stream,
/// constants, a `Seq` that traps, JSON and `par_map`.
const UNITS: [&str; 12] = [
    "0013-build-generic-instances",
    "0023-build-map-set-trees",
    "0032-build-release-every-exit",
    "0055-build-three-tasks-draw",
    "0111-build-stream-package-fill",
    "0151-build-time-members",
    "0193-build-assert-proves-checks",
    "0231-build-constant-first-read-by-a-task",
    "0243-build-seq-trap-live",
    "0271-build-json-float-refine",
    "0369-build-par-map-gives-up-in-constant",
    "1159-build-release-constants",
];

/// The cases also built with `agl build --release` (BK-140): collections,
/// closures, float arithmetic, tasks, channels, what an optimiser once
/// changed (BK-119, BK-120), a trap of an operation, in a deep call, at the
/// call limit and in a task, what a release refuses, and the checks it keeps
/// and leaves out (design 956).
const RELEASE: [&str; 26] = [
    "0023-build-map-set-trees",
    "0024-build-closures",
    "0025-build-floats",
    "0056-build-tasks-join-values",
    "0072-build-channel-closes-at-scope-end",
    "0277-build-pow-constant-operand",
    "0278-build-json-bool-computed",
    "0288-build-release-todo",
    "0336-build-release-todo-in-example",
    "0337-build-release-todo-in-dependency",
    "0338-build-release-private-decode",
    "0339-build-release-dependency",
    "1020-build-int8-overflow",
    "1035-build-call-depth",
    "1053-build-depth-trap-releases",
    "1064-build-trap-in-task",
    "1152-build-release-requires-violated",
    "1153-build-release-todo-in-dependency-not-built",
    "1154-build-release-private-clauses",
    "1155-build-release-pub-requires",
    "1156-build-release-invariants",
    "1157-build-release-pub-invariant",
    "1158-build-release-clause-traps",
    "1159-build-release-constants",
    "1167-build-release-unreachable-pub",
    "1168-build-release-other-checks",
];

/// What is wrong with the `release-*` files of `case`, whose name is `name`:
/// they need a `release-status`, a case of [`RELEASE`], and something that
/// differs from the plain files.
fn release_files(case: &Path, name: &str) -> Vec<String> {
    let read = |f: &str| std::fs::read_to_string(case.join(f)).ok();
    let files = ["stdout", "stderr", "status"].map(|f| (read(&format!("release-{f}")), read(f)));
    if files.iter().all(|(release, _)| release.is_none()) {
        return Vec::new();
    }
    let mut wrong = Vec::new();
    if files.last().is_some_and(|(status, _)| status.is_none()) {
        wrong.push("has a `release-*` file but no `release-status`".into());
    }
    if !RELEASE.contains(&name) {
        wrong.push("has a `release-*` file but is not in `RELEASE`".into());
    }
    if (files.iter()).all(|(r, p)| r.as_deref().unwrap_or("") == p.as_deref().unwrap_or("")) {
        wrong.push("its `release-*` files equal the plain ones".into());
    }
    wrong
}

#[test]
fn a_release_file_needs_its_status_and_a_difference() {
    let case = Path::new(env!("CARGO_TARGET_TMPDIR")).join("release-files");
    let judge = |name: &str, files: &[(&str, &str)]| {
        let _ = std::fs::remove_dir_all(&case);
        std::fs::create_dir_all(&case).unwrap();
        for (f, text) in [("stdout", "a\n"), ("status", "0\n")].iter().chain(files) {
            std::fs::write(case.join(f), text).unwrap();
        }
        release_files(&case, name).join("; ")
    };
    let listed = RELEASE[0];
    let (out, status) = (("release-stdout", "b\n"), ("release-status", "0\n"));
    assert_eq!(judge(listed, &[]), "");
    assert_eq!(judge(listed, &[out, status]), "");
    assert_eq!(judge(listed, &[("release-status", "1\n")]), "");
    for (name, files, says) in [
        (listed, &[out][..], "no `release-status`"),
        ("unlisted", &[out, status], "not in `RELEASE`"),
        (
            listed,
            &[("release-stdout", "a\n"), status],
            "equal the plain",
        ),
    ] {
        let wrong = judge(name, files);
        assert!(wrong.contains(says), "{files:?}: {wrong:?}");
    }
}

/// How a case is built.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Mode {
    Plain,
    /// With the ownership pass off; see [`NAIVE`].
    Naive,
    /// With `--release`; see [`RELEASE`].
    Release,
    /// In several units; see [`UNITS`].
    Units,
}

/// Runs `exe`, built of `case`, with `more` in its environment, and gives its
/// stdout, stderr and status. `counts` is what `build-stats` asks of it.
fn run_built(
    case: &Path,
    exe: &Path,
    name: &str,
    more: &[(&str, &str)],
    counts: &str,
    failures: &mut Vec<String>,
) -> Option<[String; 3]> {
    let args = std::fs::read_to_string(case.join("args")).unwrap_or_default();
    let stats = exe.with_extension("stats");
    let _ = std::fs::remove_file(&stats);
    let mut run = with_env(program(case, exe), case, name, &[]);
    let scratch = Scratch::of(case, "build");
    if let Some(s) = &scratch {
        run.current_dir(&s.0);
    }
    if !workers_told(case) {
        run.env("AGL_WORKERS", "1");
    }
    // A case that times what other workers save it waits longer for that.
    let stressed = more.iter().any(|(name, _)| *name == "AGL_RT_STRESS");
    if on_several(case) && stress_seeds().is_some() && !one_core() && !stressed {
        run.env("AGL_TEST_HELPED", "1");
    }
    // `with_env` clears the environment; the counters go to a file, never
    // stdout or stderr (BK-20).
    run.env("AGL_RT_STATS", &stats)
        .envs(more.iter().copied())
        .args(args.lines());
    let Some(ran) = output_within(run, Some(case)) else {
        failures.push(format!("{name}: the built program ran past {DEADLINE:?}"));
        return None;
    };
    if let Some(why) = count_failure(&ran, &stats, counts) {
        failures.push(format!("{name}: {why}"));
    }
    Some([
        String::from_utf8_lossy(&ran.stdout).into_owned(),
        String::from_utf8_lossy(&ran.stderr).into_owned(),
        format!("{}\n", ran.status.code().unwrap_or(-1)),
    ])
}

/// Whether the `env` file of `case` says how many workers it has.
fn workers_told(case: &Path) -> bool {
    std::fs::read_to_string(case.join("env")).is_ok_and(|env| env.contains("AGL_WORKERS="))
}

/// Whether the `env` file of `case` asks for more than one worker, or for the
/// default.
fn on_several(case: &Path) -> bool {
    let env = std::fs::read_to_string(case.join("env")).unwrap_or_default();
    env.contains("AGL_WORKERS=") && !env.contains("AGL_WORKERS=1\n")
}

/// Whether the host has one core, as far as `std` can say.
fn one_core() -> bool {
    std::thread::available_parallelism().is_ok_and(|n| n.get() == 1)
}

/// `stdout` without the lines that say whether other workers saved time.
fn untimed(stdout: &str) -> String {
    let lines = stdout.split_inclusive('\n');
    lines
        .filter(|line| !line.starts_with("other workers help: "))
        .collect()
}

/// The seeds that [`on_four_workers`] runs a case under: those that
/// `AGL_STRESS_SEEDS` lists, else three. With `none`, for a runtime that has one
/// worker only, that is skipped (`None`).
fn stress_seeds() -> Option<Vec<String>> {
    let seeds = std::env::var("AGL_STRESS_SEEDS").unwrap_or_else(|_| "1 2 3".into());
    (seeds != "none").then(|| seeds.split_whitespace().map(String::from).collect())
}

/// Whether the suite is asked for the cases that [`on_four_workers`] runs, and
/// no others: `sanitize.sh` runs these again with a runtime of several workers.
fn only_tasks() -> bool {
    std::env::var_os("AGL_SUITE_ONLY_TASKS").is_some()
}

/// Runs `exe`, built of `case`, on four workers too (design 997), if it may
/// start tasks: it is to do what it did on one, `ran`. Then under
/// `AGL_RT_STRESS`, which moves tasks about so much that lines of several come
/// in any order: only its status is to be the same, and the runtime is to find
/// nothing wrong. A case whose `env` file says how many workers it has only
/// runs under stress: one written for four then prints the same, but for the
/// line that says whether other workers saved time, and one that asks for one
/// worker pins the order that tasks run in. One of the latter that
/// has a limit counts on when its tasks end, and is not run at all. One that
/// asks for another number of workers, or for the default, compares times, which
/// stress makes meaningless: only its status is to be the same there.
fn on_four_workers(
    case: &Path,
    exe: &Path,
    name: &str,
    ran: &[String; 3],
    failures: &mut Vec<String>,
) {
    let Some(seeds) = stress_seeds().filter(|_| runs_on_several(case)) else {
        return;
    };
    let env = std::fs::read_to_string(case.join("env")).unwrap_or_default();
    if !workers_told(case) {
        let four = run_built(case, exe, name, &[("AGL_WORKERS", "4")], "", failures);
        if let Some(four) = four.filter(|four| four != ran) {
            failures.push(format!(
                "{name}: differs with AGL_WORKERS=4\n--- one worker\n{}--- four\n{}",
                ran.concat(),
                four.concat()
            ));
        }
    }
    for seed in seeds {
        let more = [("AGL_WORKERS", "4"), ("AGL_RT_STRESS", seed.as_str())];
        let Some(got) = run_built(case, exe, name, &more, "", failures) else {
            continue;
        };
        let differs = if env.contains("AGL_WORKERS=4\n") {
            untimed(&got[0]) != untimed(&ran[0]) || got[1..] != ran[1..]
        } else {
            got[2] != ran[2]
        };
        if differs || got[1].contains("agl: internal error") {
            failures.push(format!(
                "{name}: under AGL_RT_STRESS={seed} on four workers\n{}",
                got.concat()
            ));
        }
    }
}

/// Whether [`on_four_workers`] is for `case`.
fn runs_on_several(case: &Path) -> bool {
    let [env, package] =
        ["env", "agl.toml"].map(|f| std::fs::read_to_string(case.join(f)).unwrap_or_default());
    let rests_on_one = env.contains("AGL_WORKERS=1\n") && package.contains("[bootstrap.limits]");
    starts_tasks(&case.join("src")) && !rests_on_one
}

/// Whether a source file under `dir` has a call that starts tasks.
fn starts_tasks(dir: &Path) -> bool {
    let Ok(files) = std::fs::read_dir(dir) else {
        return false;
    };
    files.flatten().any(|f| {
        let at = f.path();
        if at.is_dir() {
            return starts_tasks(&at);
        }
        let text = std::fs::read_to_string(at).unwrap_or_default();
        [
            ".spawn(",
            ".par_map(",
            "task.each(",
            ".lines(",
            ".chunks(",
            "net.serve(",
            "http.serve(",
        ]
        .iter()
        .any(|call| text.contains(call))
    })
}

/// Builds and runs `case`, pushing what is wrong onto `failures`: a
/// refusal when `skip` names why it is expected, else the case's files and
/// counts. A naive build checks no `build-stats`, as it copies more.
fn check(
    case: &Path,
    name: &str,
    out_dir: &Path,
    skip: Option<&String>,
    mode: Mode,
    failures: &mut Vec<String>,
) {
    let exe = out_dir.join(name.replace(' ', "-"));
    let _ = std::fs::remove_file(&exe);
    // The build alone also sees where clang is and its temporary
    // directory; the program sees what `agl run` saw.
    let agl = Command::new(env!("CARGO_BIN_EXE_agl"));
    let mut cmd = with_env(agl, case, name, &["AGL_CLANG", "TMPDIR", "HOME"]);
    cmd.arg("build").arg("-o").arg(&exe);
    match mode {
        Mode::Plain => {}
        Mode::Naive => {
            cmd.env("AGL_BUILD_NAIVE_COUNTS", "1");
        }
        Mode::Release => {
            cmd.arg("--release");
        }
        Mode::Units => {
            cmd.env("AGL_BUILD_SPLIT_FROM", "0");
        }
    }
    let Some(built) = output_within(cmd, None) else {
        failures.push(format!("{name}: the build ran past {DEADLINE:?}"));
        return;
    };
    let bstatus = built.status.code().unwrap_or(-1);
    let berr = String::from_utf8_lossy(&built.stderr).into_owned();
    if let Some(why) = skip {
        if bstatus != 2 || !berr.contains("is not compiled yet") {
            failures.push(format!(
                "{name}: listed in build-skip ({why}), but the build gave status {bstatus}:\n{berr}"
            ));
        }
        // A refusal names types as a program writes them (#730).
        if let Ok(want) = std::fs::read_to_string(case.join("build-stderr"))
            && berr != want
        {
            failures.push(format!(
                "{name}: the refusal printed\n{berr}but `build-stderr` holds\n{want}"
            ));
        }
        if exe.exists() {
            failures.push(format!(
                "{name}: the build refused, but wrote {}",
                exe.display()
            ));
        }
        return;
    }
    if case.join("build-stderr").exists() {
        failures.push(format!(
            "{name}: has `build-stderr` but is not listed in build-skip"
        ));
    }
    if bstatus != 0 && exe.exists() {
        failures.push(format!("{name}: the build failed, but wrote a program"));
    }
    let case_name = case.file_name().unwrap_or_default().to_string_lossy();
    failures.extend((release_files(case, &case_name).iter()).map(|w| format!("{name}: {w}")));
    let differs = mode == Mode::Release && case.join("release-status").exists();
    let want = |f: &str| std::fs::read_to_string(case.join(f)).unwrap_or_default();
    let got = if bstatus == 0 {
        let counts = if mode == Mode::Naive || differs {
            String::new()
        } else {
            want("build-stats")
        };
        let Some(ran) = run_built(case, &exe, name, &[], &counts, failures) else {
            return;
        };
        if mode == Mode::Plain {
            on_four_workers(case, &exe, name, &ran, failures);
        }
        ran
    } else {
        [
            String::from_utf8_lossy(&built.stdout).into_owned(),
            berr,
            format!("{bstatus}\n"),
        ]
    };
    failures.extend(compiled_files(case).iter().map(|w| format!("{name}: {w}")));
    // What `compiled-*` holds of several workers, one does not do, and several
    // on one core save no time. Where `std` says there is one core, a quota may
    // pay for more than one, and then the runtime has two: either is right.
    let either = one_core() && on_several(case);
    let one_of_several = on_several(case) && (stress_seeds().is_none() || either);
    for (file, got) in ["stdout", "stderr", "status"].iter().zip(got) {
        let compiled = || {
            std::fs::read_to_string(case.join(format!("compiled-{file}")))
                .unwrap_or_else(|_| want(file))
        };
        let w = if differs {
            want(&format!("release-{file}"))
        } else if one_of_several {
            want(file)
        } else {
            compiled()
        };
        if w != got && !(either && got == compiled()) {
            failures.push(format!(
                "{name}: {file} differs\n--- expected\n{w}--- actual\n{got}"
            ));
        }
    }
}
