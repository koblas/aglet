//! The `conformance/agl-run/` suite (design 586, decision AR-7): each
//! case is a package; `agl run` runs in its directory with the real `Io`,
//! and its stdout, stderr and exit status must equal the case's `stdout`,
//! `stderr` and `status` files. A case named `0NNN` accepts (status 0); one
//! named `1NNN` rejects (any other status), as decision C-4 has it.
//!
//! An `args` file gives `main`'s arguments, one a line, empty lines
//! included, passed after `--`. An `env` file gives the environment, one
//! `K=V` a line; the process gets only that and `PATH`. Standard input is
//! closed.
//!
//! Set `UPDATE_EXPECT=1` to rewrite the expected files from current output,
//! then read every changed file before committing it.

// reason: a test harness; a failed setup step should stop the test.
#![allow(clippy::panic, clippy::expect_used, clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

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
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_agl"));
        cmd.arg("run")
            .arg("--")
            .args(args.lines())
            .current_dir(&case)
            .env_clear()
            .stdin(Stdio::null());
        if let Some(path) = std::env::var_os("PATH") {
            cmd.env("PATH", path);
        }
        for line in env.lines().filter(|l| !l.is_empty()) {
            let (k, v) = line
                .split_once('=')
                .unwrap_or_else(|| panic!("{name}/env: `{line}` is not K=V"));
            cmd.env(k, v);
        }
        let out = cmd.output().expect("run agl");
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
