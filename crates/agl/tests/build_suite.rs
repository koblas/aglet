//! The compiled mode of `conformance/agl-run/` (DOC-SPEC 15: every `run`
//! case executes in the interpreter and in the compiled build; design
//! 707, BK-9). For each case `agl build` runs in its directory. A build
//! that fails must print what `agl run` printed and stop with its status
//! (its `stdout` file must be empty); a build that succeeds is run with the
//! case's `args` and `env`, and its stdout, stderr and status must equal
//! the case's files, which `agl run` blessed. This test never writes them.
//!
//! `conformance/agl-run/build-skip` lists, one `name reason` a line, the
//! cases the build refuses: each must stop with status 2 and `is not
//! compiled yet`, and one that builds fails the test, so the list cannot go
//! stale. clang (`$AGL_CLANG`, else `clang`) must be present: without it
//! the test fails rather than skips (BK-8).

// reason: a test harness; a failed setup step should stop the test.
#![allow(clippy::panic, clippy::expect_used, clippy::unwrap_used)]

use std::collections::HashMap;
use std::io::Read;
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
    for line in env.lines().filter(|l| !l.is_empty()) {
        let (k, v) = line
            .split_once('=')
            .unwrap_or_else(|| panic!("{name}/env: `{line}` is not K=V"));
        cmd.env(k, v);
    }
    cmd
}

/// How long a build or a built program may run before it is killed and
/// the case fails, so a miscompiled loop cannot hang the suite.
const DEADLINE: Duration = Duration::from_secs(30);

/// `cmd`'s output, or `None` when it ran past [`DEADLINE`] and was killed.
fn output_within(mut cmd: Command) -> Option<Output> {
    let mut child = cmd
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn");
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
    Some(Output {
        status,
        stdout: out.join().expect("stdout reader"),
        stderr: err.join().expect("stderr reader"),
    })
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
        let exe = out_dir.join(&name);
        let _ = std::fs::remove_file(&exe);
        // The build alone also sees where clang is and its temporary
        // directory; the program sees what `agl run` saw.
        let agl = Command::new(env!("CARGO_BIN_EXE_agl"));
        let mut cmd = with_env(agl, &case, &name, &["AGL_CLANG", "TMPDIR", "HOME"]);
        cmd.arg("build").arg("-o").arg(&exe);
        let Some(built) = output_within(cmd) else {
            failures.push(format!("{name}: the build ran past {DEADLINE:?}"));
            continue;
        };
        let bstatus = built.status.code().unwrap_or(-1);
        let berr = String::from_utf8_lossy(&built.stderr).into_owned();
        if let Some(why) = skip.get(&name) {
            if bstatus != 2 || !berr.contains("is not compiled yet") {
                failures.push(format!(
                    "{name}: listed in build-skip ({why}), but the build gave status {bstatus}:\n{berr}"
                ));
            }
            if exe.exists() {
                failures.push(format!(
                    "{name}: the build refused, but wrote {}",
                    exe.display()
                ));
            }
            continue;
        }
        let want = |f: &str| std::fs::read_to_string(case.join(f)).unwrap_or_default();
        let got = if bstatus == 0 {
            let args = want("args");
            let mut run = with_env(Command::new(&exe), &case, &name, &[]);
            run.args(args.lines());
            let Some(ran) = output_within(run) else {
                failures.push(format!("{name}: the built program ran past {DEADLINE:?}"));
                continue;
            };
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
        for (file, got) in ["stdout", "stderr", "status"].iter().zip(got) {
            let w = want(file);
            if w != got {
                failures.push(format!(
                    "{name}: {file} differs\n--- expected\n{w}--- actual\n{got}"
                ));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} compiled agl-run failures:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
