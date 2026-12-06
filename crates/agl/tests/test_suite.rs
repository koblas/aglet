//! The `conformance/test/` suite (design note 028, decision IN-2): each
//! case is a package; `agl test` runs in its directory, and its stdout and
//! exit status must equal `expected.txt` and `status`. A case named `0NNN`
//! accepts (status 0) and one named `1NNN` rejects (status 1), as decision
//! C-4 has it. An `args` file in a case gives `agl test` more arguments,
//! one a line.
//!
//! Set `UPDATE_EXPECT=1` to rewrite the expected files from current output,
//! then read every changed file before committing it.

// reason: a test harness; a failed setup step should stop the test.
#![allow(clippy::panic, clippy::expect_used, clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::process::Command;

fn cases() -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/test");
    let mut v: Vec<_> = std::fs::read_dir(&root)
        .unwrap_or_else(|e| panic!("conformance/test: {e}"))
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    v.sort();
    v
}

/// The exit status a case's name promises (C-4): `0NNN-name` or
/// `1NNN-name`, with a lower-case name.
fn case_status(name: &str) -> Option<i32> {
    let (num, rest) = name.split_once('-')?;
    let ok = num.len() == 4
        && num.bytes().all(|b| b.is_ascii_digit())
        && !rest.is_empty()
        && rest
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    match num.as_bytes().first() {
        Some(b'0') if ok => Some(0),
        Some(b'1') if ok => Some(1),
        _ => None,
    }
}

#[test]
fn test_suite() {
    let update = std::env::var_os("UPDATE_EXPECT").is_some();
    let mut failures = Vec::new();
    let all = cases();
    assert!(!all.is_empty(), "no conformance/test cases");
    for case in all {
        let name = case.file_name().unwrap().to_string_lossy().into_owned();
        let Some(want_status) = case_status(&name) else {
            failures.push(format!("{name}: not named 0NNN-name or 1NNN-name"));
            continue;
        };
        // An optional `args` file: more arguments for `agl test`, one a line.
        let args = std::fs::read_to_string(case.join("args")).unwrap_or_default();
        let out = Command::new(env!("CARGO_BIN_EXE_agl"))
            .arg("test")
            .args(args.lines().map(str::trim).filter(|l| !l.is_empty()))
            .current_dir(&case)
            .output()
            .expect("run agl");
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&out.stderr);
        let status = out.status.code().unwrap_or(-1);
        if !stderr.is_empty() {
            failures.push(format!("{name}: stderr is not empty:\n{stderr}"));
        }
        if status != want_status {
            failures.push(format!(
                "{name}: exit status {status}, but the case's name says {want_status}"
            ));
        }
        let expected = case.join("expected.txt");
        let status_file = case.join("status");
        if update {
            std::fs::write(&expected, &stdout).unwrap();
            std::fs::write(&status_file, format!("{status}\n")).unwrap();
            continue;
        }
        let want = std::fs::read_to_string(&expected).unwrap_or_default();
        if want != stdout {
            failures.push(format!(
                "{name}: stdout differs\n--- expected\n{want}--- actual\n{stdout}"
            ));
        }
        let pinned = std::fs::read_to_string(&status_file).unwrap_or_default();
        if pinned.trim() != status.to_string() {
            failures.push(format!(
                "{name}: status file says {}, actual {status}",
                pinned.trim()
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} conformance/test failures:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
