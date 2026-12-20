//! The `conformance/agl-run/` suite (design 586, decision AR-7): each
//! case is a package; `agl run` runs in its directory with the real `Io`,
//! and its stdout, stderr and exit status must equal the case's `stdout`,
//! `stderr` and `status` files. A case named `0NNN` accepts (status 0); one
//! named `1NNN` rejects (any other status), as decision C-4 has it.
//!
//! An `args` file gives `main`'s arguments, one a line, empty lines
//! included, passed after `--`. An `env` file gives the environment, one
//! `K=V` a line; the process gets only that and `PATH`, and with a `tls`
//! file first the loopback TLS server's variables (AR-67,
//! [`common::tls`]), which `env` lines override: its `AGL_TLS_*` ports
//! and the test root, as `SSL_CERT_FILE` when the `tls` file is empty or
//! as `SSL_CERT_DIR` alone when it reads `cert-dir`. Standard input is
//! the case's `stdin` file, given as a regular file; or a pipe that
//! `stdin-hold`'s bytes are written to and that stays open until the
//! process exits; or, with a `stdin-dir` file, the case's own directory,
//! whose every read fails; else `/dev/null` (decision AR-21). With a
//! `stdin-closed` file the process starts with descriptor 0 closed, run
//! through `sh` (AR-50). A run past 30 s is
//! killed and fails the case, so a lost wakeup fails rather than hangs.
//!
//! Set `UPDATE_EXPECT=1` to rewrite the expected files from current output,
//! then read every changed file before committing it.

// reason: a test harness; a failed setup step should stop the test.
#![allow(clippy::panic, clippy::expect_used, clippy::unwrap_used)]

mod common;

use common::Scratch;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

/// How long `agl run` may run a case before it is killed.
const DEADLINE: Duration = Duration::from_secs(30);

/// `cmd`'s output with `case`'s standard input (AR-21), or `None` when it
/// ran past [`DEADLINE`] and was killed.
fn output_within(mut cmd: Command, case: &Path) -> Option<Output> {
    let hold = std::fs::read(case.join("stdin-hold")).ok();
    if hold.is_some() {
        cmd.stdin(Stdio::piped());
    } else if let Ok(f) = std::fs::File::open(case.join("stdin")) {
        cmd.stdin(Stdio::from(f));
    } else if case.join("stdin-dir").exists() {
        cmd.stdin(Stdio::from(
            std::fs::File::open(case).expect("open the case's directory"),
        ));
    } else {
        cmd.stdin(Stdio::null());
    }
    let mut child = cmd
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn");
    // Held until the process exits: its reads never see the end.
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
    let out = drain(child.stdout.take().map(|r| Box::new(r) as _));
    let err = drain(child.stderr.take().map(|r| Box::new(r) as _));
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
        std::thread::sleep(Duration::from_millis(5));
    };
    drop(held);
    Some(Output {
        status,
        stdout: out.join().expect("stdout reader"),
        stderr: err.join().expect("stderr reader"),
    })
}

/// The command that runs `prog` for `case`: `prog` itself, or, with a
/// `stdin-closed` file, `prog` through `sh` with descriptor 0 closed
/// (AR-50). Arguments added later reach `prog` either way.
fn program(case: &Path, prog: &str) -> Command {
    if !case.join("stdin-closed").exists() {
        return Command::new(prog);
    }
    let mut cmd = Command::new("/bin/sh");
    cmd.arg("-c").arg(r#"exec "$0" "$@" <&-"#).arg(prog);
    cmd
}

fn cases() -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/agl-run");
    let mut v: Vec<_> = std::fs::read_dir(&root)
        .unwrap_or_else(|e| panic!("conformance/agl-run: {e}"))
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    v.sort();
    v
}

/// Whether a case named `name` accepts (C-4): `Some(true)` for
/// `0NNN-name`, `Some(false)` for `1NNN-name`, with a lower-case name.
fn accepts(name: &str) -> Option<bool> {
    let (num, rest) = name.split_once('-')?;
    let ok = num.len() == 4
        && num.bytes().all(|b| b.is_ascii_digit())
        && !rest.is_empty()
        && rest
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    match num.as_bytes().first() {
        Some(b'0') if ok => Some(true),
        Some(b'1') if ok => Some(false),
        _ => None,
    }
}

#[test]
fn run_suite() {
    let update = std::env::var_os("UPDATE_EXPECT").is_some();
    let mut failures = Vec::new();
    let all = cases();
    assert!(!all.is_empty(), "no conformance/agl-run cases");
    for case in all {
        let name = case.file_name().unwrap().to_string_lossy().into_owned();
        let Some(accepting) = accepts(&name) else {
            failures.push(format!("{name}: not named 0NNN-name or 1NNN-name"));
            continue;
        };
        let args = std::fs::read_to_string(case.join("args")).unwrap_or_default();
        let env = std::fs::read_to_string(case.join("env")).unwrap_or_default();
        let scratch = Scratch::of(&case, "run");
        let mut cmd = program(&case, env!("CARGO_BIN_EXE_agl"));
        cmd.arg("run")
            .arg("--")
            .args(args.lines())
            .current_dir(scratch.as_ref().map_or(case.as_path(), |s| s.0.as_path()))
            .env_clear();
        if let Some(path) = std::env::var_os("PATH") {
            cmd.env("PATH", path);
        }
        common::tls_env(&mut cmd, &case);
        for line in env.lines().filter(|l| !l.is_empty()) {
            let (k, v) = line
                .split_once('=')
                .unwrap_or_else(|| panic!("{name}/env: `{line}` is not K=V"));
            cmd.env(k, v);
        }
        let Some(out) = output_within(cmd, &case) else {
            failures.push(format!("{name}: `agl run` ran past {DEADLINE:?}"));
            continue;
        };
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
        let status = out.status.code().unwrap_or(-1);
        if accepting != (status == 0) {
            failures.push(format!(
                "{name}: exit status {status}, but the case's name says it {}",
                if accepting { "accepts" } else { "rejects" }
            ));
        }
        let files = [
            ("stdout", stdout),
            ("stderr", stderr),
            ("status", format!("{status}\n")),
        ];
        for (file, got) in files {
            let path = case.join(file);
            if update {
                std::fs::write(&path, &got).unwrap();
                continue;
            }
            let want = std::fs::read_to_string(&path).unwrap_or_default();
            if want != got {
                failures.push(format!(
                    "{name}: {file} differs\n--- expected\n{want}--- actual\n{got}"
                ));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} conformance/agl-run failures:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
