//! The `conformance/query/` suite (design note 437): each case is a
//! package; `agl query` runs in its directory with the arguments in `args`,
//! one a line, and its stdout and exit status must equal `expected.txt`
//! and `status`. A case named `0NNN` accepts (status 0, nothing on
//! stderr); one named `1NNN` rejects with a non-zero status, which `status`
//! pins (QY-5), and its stderr must equal `stderr.txt` when that exists.
//!
//! Set `UPDATE_EXPECT=1` to rewrite the expected files from current output,
//! then read every changed file before committing it.

// reason: a test harness; a failed setup step should stop the test.
#![allow(clippy::panic, clippy::expect_used, clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::process::Command;

fn cases() -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/query");
    let mut v: Vec<_> = std::fs::read_dir(&root)
        .unwrap_or_else(|e| panic!("conformance/query: {e}"))
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    v.sort();
    v
}

/// Whether a case's name (C-4) says it accepts: `Some(true)` for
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

/// A directory that is no package, or a package with no source, is a usage
/// error (exit 2) with nothing on stdout: the case suite cannot hold
/// either, as every case is a package.
#[test]
fn query_outside_a_package_is_a_usage_error() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("query_no_package");
    let _ = std::fs::remove_dir_all(&root);
    let empty = root.join("empty");
    let no_source = root.join("no-source");
    std::fs::create_dir_all(&empty).unwrap();
    std::fs::create_dir_all(&no_source).unwrap();
    std::fs::write(no_source.join("agl.toml"), "[package]\nname = \"app\"\n").unwrap();
    for dir in [&empty, &no_source] {
        let out = Command::new(env!("CARGO_BIN_EXE_agl"))
            .args(["query", "overflow", "f"])
            .current_dir(dir)
            .output()
            .expect("run agl");
        assert_eq!(out.status.code(), Some(2), "{}", dir.display());
        assert!(out.stdout.is_empty(), "{}: stdout not empty", dir.display());
        assert!(!out.stderr.is_empty(), "{}: no message", dir.display());
    }
}

/// `agl query copies` lists nothing in the benchmark programs and the G1
/// answers (design 1000, section 5): a line there is a program to change,
/// or a wrong one to fix.
#[test]
fn no_program_we_measure_copies_in_a_loop() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let packages = |dir: &str, inner: &str| -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = std::fs::read_dir(repo.join(dir))
            .unwrap_or_else(|e| panic!("{dir}: {e}"))
            .flatten()
            .map(|e| e.path().join(inner))
            .filter(|p| p.join("agl.toml").is_file())
            .collect();
        v.sort();
        assert!(v.len() > 10, "{dir}: {} packages", v.len());
        v
    };
    let mut listed = Vec::new();
    for package in [packages("bench/suite", ""), packages("g1/tasks", "agl")].concat() {
        let out = Command::new(env!("CARGO_BIN_EXE_agl"))
            .args(["query", "copies"])
            .current_dir(&package)
            .output()
            .expect("run agl");
        if out.status.code() != Some(0) || !out.stdout.is_empty() {
            listed.push(format!(
                "{}: {}\n{}{}",
                package.display(),
                out.status,
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ));
        }
    }
    assert!(listed.is_empty(), "{}", listed.join("\n"));
}

#[test]
fn query_suite() {
    let update = std::env::var_os("UPDATE_EXPECT").is_some();
    let mut failures = Vec::new();
    let all = cases();
    assert!(!all.is_empty(), "no conformance/query cases");
    for case in all {
        let name = case.file_name().unwrap().to_string_lossy().into_owned();
        let Some(accepting) = accepts(&name) else {
            failures.push(format!("{name}: not named 0NNN-name or 1NNN-name"));
            continue;
        };
        let args = std::fs::read_to_string(case.join("args"))
            .unwrap_or_else(|e| panic!("{name}: args: {e}"));
        let out = Command::new(env!("CARGO_BIN_EXE_agl"))
            .arg("query")
            .args(args.lines().map(str::trim).filter(|l| !l.is_empty()))
            .current_dir(&case)
            .output()
            .expect("run agl");
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&out.stderr);
        let status = out.status.code().unwrap_or(-1);
        if accepting && status != 0 {
            failures.push(format!(
                "{name}: exit status {status}, but the case's name says 0"
            ));
        }
        if !accepting && status == 0 {
            failures.push(format!(
                "{name}: exit status 0, but the case's name says non-zero"
            ));
        }
        if accepting && !stderr.is_empty() {
            failures.push(format!("{name}: stderr is not empty:\n{stderr}"));
        }
        let expected = case.join("expected.txt");
        let status_file = case.join("status");
        let stderr_file = case.join("stderr.txt");
        if update {
            std::fs::write(&expected, &stdout).unwrap();
            std::fs::write(&status_file, format!("{status}\n")).unwrap();
            if !accepting {
                std::fs::write(&stderr_file, stderr.as_bytes()).unwrap();
            }
            continue;
        }
        if let Ok(want) = std::fs::read_to_string(&stderr_file)
            && want != stderr
        {
            failures.push(format!(
                "{name}: stderr differs\n--- expected\n{want}--- actual\n{stderr}"
            ));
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
        "{} conformance/query failures:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
