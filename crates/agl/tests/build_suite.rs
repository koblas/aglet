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
//! reads `cert-dir`. Where its compiled mode
//! differs on purpose (`https`, AR-63), `compiled-stdout` and
//! `compiled-stderr` stand in for `stdout` and `stderr`; a `compiled-*`
//! file without a `tls` file, equal to the file it stands in for, or for
//! `status` fails the case (AR-68).
//!
//! `conformance/agl-run/build-skip` lists, one `name reason` a line, the
//! cases the build refuses: each must stop with status 2 and `is not
//! compiled yet`, and one that builds fails the test, so the list cannot go
//! stale. A listed case with a `build-stderr` file must print exactly
//! that; an unlisted case must have none. clang (`$AGL_CLANG`, else `clang`) must be present: without it
//! the test fails rather than skips (BK-8).

// reason: a test harness; a failed setup step should stop the test.
#![allow(clippy::panic, clippy::expect_used, clippy::unwrap_used)]

mod common;

use common::Scratch;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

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

/// How long a build or a built program may run before it is killed and
/// the case fails, so a miscompiled loop cannot hang the suite.
const DEADLINE: Duration = Duration::from_secs(30);

/// `cmd`'s output, or `None` when it ran past [`DEADLINE`] and was killed.
/// With `stdin`, the program gets that case's standard input as
/// `run_suite` gives `agl run` (AR-21): the `stdin` file, a pipe holding
/// `stdin-hold`'s bytes and kept open until it exits, or the case's own
/// directory with a `stdin-dir` file; else `/dev/null`.
fn output_within(mut cmd: Command, stdin: Option<&Path>) -> Option<Output> {
    let hold = stdin.and_then(|c| std::fs::read(c.join("stdin-hold")).ok());
    if hold.is_some() {
        cmd.stdin(Stdio::piped());
    } else if let Some(f) = stdin.and_then(|c| std::fs::File::open(c.join("stdin")).ok()) {
        cmd.stdin(Stdio::from(f));
    } else if let Some(c) = stdin.filter(|c| c.join("stdin-dir").exists()) {
        cmd.stdin(Stdio::from(
            std::fs::File::open(c).expect("open the case's directory"),
        ));
    } else {
        // Never the test process's own: a read would wait on a terminal.
        cmd.stdin(Stdio::null());
    }
    let mut child = cmd
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn");
    // Held until the program exits: its reads never see the end.
    let held = child.stdin.take().map(|mut w| {
        let _ = w.write_all(hold.as_deref().unwrap_or_default());
        w
    });
    let drain = |r: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut r) = r {
                let _ = r.read_to_end(&mut buf);
            }
            buf
        })
    };
    let out = drain(
        child
            .stdout
            .take()
            .map(|r| Box::new(r) as Box<dyn Read + Send>),
    );
    let err = drain(
        child
            .stderr
            .take()
            .map(|r| Box::new(r) as Box<dyn Read + Send>),
    );
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().expect("wait") {
            break status;
        }
        if start.elapsed() > DEADLINE {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    drop(held);
    Some(Output {
        status,
        stdout: out.join().expect("stdout reader"),
        stderr: err.join().expect("stderr reader"),
    })
}

/// The `key value` lines of the `AGL_RT_STATS` file at `path`.
fn read_stats(path: &Path) -> HashMap<String, i64> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let (k, v) = l.split_once(' ')?;
            Some((k.to_string(), v.trim().parse().ok()?))
        })
        .collect()
}

/// What is wrong with the counts of a built program's run, if anything:
/// a count error (status 3), or, on a normal exit (status 0 or 1) or a
/// trap (101, unwound; design 712), no stats file, a `live` count other
/// than zero, or a counter other than the case's `build-stats` file names
/// (`want`, `key value` lines; BK-20). Out of memory and a native stack
/// overflow end the process at once and are not checked (BK-24).
fn count_failure(ran: &Output, stats: &Path, want: &str) -> Option<String> {
    let status = ran.status.code().unwrap_or(-1);
    let stderr = String::from_utf8_lossy(&ran.stderr);
    if status == 3 || stderr.contains("agl: count error") {
        return Some("a count reached zero twice (`agl: count error`)".into());
    }
    // The runtime's direct exits (out of memory, native stack overflow, a
    // deadlock: BK-37) write no stats file; an unwound trap does. Both
    // signals are needed: a trap that exited without unwinding must still
    // fail the check.
    let direct_exit = status == 101
        && !stats.exists()
        && (stderr.contains("agl: out of memory")
            || stderr.contains("agl: stack overflow")
            || stderr.contains(": deadlock: no task can run\n"));
    if !matches!(status, 0 | 1 | 101) || direct_exit {
        return None;
    }
    let got = read_stats(stats);
    match got.get("live") {
        None => return Some(format!("no `live` line in {}", stats.display())),
        Some(0) => {}
        Some(n) => return Some(format!("{n} allocations live at exit, want 0")),
    }
    let wrong: Vec<String> = want
        .lines()
        .filter_map(|l| {
            let (k, v) = l.split_once(' ')?;
            let v: i64 = v.trim().parse().ok()?;
            let g = got.get(k).copied();
            (g != Some(v)).then(|| format!("`{k}` is {g:?}, want {v}"))
        })
        .collect();
    (!wrong.is_empty()).then(|| format!("build-stats differ: {}", wrong.join(", ")))
}

#[test]
fn build_suite() {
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
    let out_dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("build_suite");
    std::fs::create_dir_all(&out_dir).unwrap();
    let mut cases: Vec<PathBuf> = std::fs::read_dir(root())
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    cases.sort();
    let mut failures = Vec::new();
    for name in skip.keys() {
        if !cases
            .iter()
            .any(|c| c.file_name().is_some_and(|n| n == name.as_str()))
        {
            failures.push(format!("build-skip: no case `{name}`"));
        }
    }
    for case in cases {
        let name = case.file_name().unwrap().to_string_lossy().into_owned();
        check(
            &case,
            &name,
            &out_dir,
            skip.get(&name),
            false,
            &mut failures,
        );
    }
    for name in NAIVE {
        let case = root().join(name);
        check(
            &case,
            &format!("{name} (naive)"),
            &out_dir,
            None,
            true,
            &mut failures,
        );
    }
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

/// Builds and runs `case`, pushing what is wrong onto `failures`: a
/// refusal when `skip` names why it is expected, else the case's files and
/// counts. A `naive` build checks no `build-stats`, as it copies more.
fn check(
    case: &Path,
    name: &str,
    out_dir: &Path,
    skip: Option<&String>,
    naive: bool,
    failures: &mut Vec<String>,
) {
    let exe = out_dir.join(name.replace(' ', "-"));
    let _ = std::fs::remove_file(&exe);
    // The build alone also sees where clang is and its temporary
    // directory; the program sees what `agl run` saw.
    let agl = Command::new(env!("CARGO_BIN_EXE_agl"));
    let mut cmd = with_env(agl, case, name, &["AGL_CLANG", "TMPDIR", "HOME"]);
    if naive {
        cmd.env("AGL_BUILD_NAIVE_COUNTS", "1");
    }
    cmd.arg("build").arg("-o").arg(&exe);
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
    let want = |f: &str| std::fs::read_to_string(case.join(f)).unwrap_or_default();
    let got = if bstatus == 0 {
        let args = want("args");
        let mut stats = exe.clone();
        stats.set_extension("stats");
        let _ = std::fs::remove_file(&stats);
        let mut run = with_env(program(case, &exe), case, name, &[]);
        let scratch = Scratch::of(case, "build");
        if let Some(s) = &scratch {
            run.current_dir(&s.0);
        }
        // `with_env` clears the environment; the counters go to a
        // file, never stdout or stderr (BK-20).
        run.env("AGL_RT_STATS", &stats).args(args.lines());
        let Some(ran) = output_within(run, Some(case)) else {
            failures.push(format!("{name}: the built program ran past {DEADLINE:?}"));
            return;
        };
        let counts = if naive {
            String::new()
        } else {
            want("build-stats")
        };
        if let Some(why) = count_failure(&ran, &stats, &counts) {
            failures.push(format!("{name}: {why}"));
        }
        [
            String::from_utf8_lossy(&ran.stdout).into_owned(),
            String::from_utf8_lossy(&ran.stderr).into_owned(),
            format!("{}\n", ran.status.code().unwrap_or(-1)),
        ]
    } else {
        [
            String::from_utf8_lossy(&built.stdout).into_owned(),
            berr,
            format!("{bstatus}\n"),
        ]
    };
    let tls = case.join("tls").exists();
    if case.join("compiled-status").exists() {
        failures.push(format!(
            "{name}: has `compiled-status`, but a case's status is the same in both modes (AR-68)"
        ));
    }
    for (file, got) in ["stdout", "stderr", "status"].iter().zip(got) {
        let mut w = want(file);
        let compiled = format!("compiled-{file}");
        if let Ok(c) = std::fs::read_to_string(case.join(&compiled)) {
            if !tls {
                failures.push(format!(
                    "{name}: has `{compiled}` but no `tls` file (AR-68)"
                ));
            }
            if c == w {
                failures.push(format!("{name}: `{compiled}` equals `{file}` (AR-68)"));
            }
            w = c;
        }
        if w != got {
            failures.push(format!(
                "{name}: {file} differs\n--- expected\n{w}--- actual\n{got}"
            ));
        }
    }
}
