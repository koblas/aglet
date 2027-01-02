//! The `conformance/oracle/` suite (design 1092): each case is two states
//! of one package. `before/` is committed on branch `main` of a new
//! repository, `after/` takes its place with nothing committed, and `agl
//! oracle-diff` with the lines of `args` runs there. Its stdout and exit
//! status must equal `expected.txt` and `status`, and its stderr
//! `stderr.txt` when the case has one. A case named `0NNN` accepts (status
//! 0) and one named `1NNN` rejects (any other status), as decision C-4 has
//! it. `README` says what a case is for.
//!
//! Set `UPDATE_EXPECT=1` to rewrite the expected files from current output,
//! then read every changed file before committing it.

// reason: a test harness; a failed setup step should stop the test.
#![allow(clippy::panic, clippy::expect_used, clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::process::Command;

fn cases() -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/oracle");
    let mut v: Vec<_> = std::fs::read_dir(&root)
        .unwrap_or_else(|e| panic!("conformance/oracle: {e}"))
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

/// Keeps the user's and the system's git settings and ignore files from
/// `command`, and any repository the environment names.
fn isolated(command: &mut Command) -> &mut Command {
    let none = Path::new(env!("CARGO_TARGET_TMPDIR")).join("oracle_suite_home");
    command
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("HOME", &none)
        .env("XDG_CONFIG_HOME", &none)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
}

/// Runs git in `dir` with a fixed identity.
fn git(dir: &Path, args: &[&str]) {
    let out = isolated(&mut Command::new("git"))
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(["-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"])
        .args(args)
        .output()
        .expect("run git");
    assert!(out.status.success(), "git {args:?}: {out:?}");
}

/// Copies every file below `from` to the same place below `to`.
fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let to = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy(&e.path(), &to);
        } else {
            std::fs::copy(e.path(), to).unwrap();
        }
    }
}

/// Removes everything in `dir` but the repository.
fn clear(dir: &Path) {
    for e in std::fs::read_dir(dir).unwrap() {
        let e = e.unwrap();
        if e.file_name() == ".git" {
            continue;
        }
        if e.file_type().unwrap().is_dir() {
            std::fs::remove_dir_all(e.path()).unwrap();
        } else {
            std::fs::remove_file(e.path()).unwrap();
        }
    }
}

/// `case` in a new repository: its first state committed, its second in
/// the working tree.
fn repository(case: &Path, name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("oracle_suite")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    copy(&case.join("before"), &dir);
    git(&dir, &["init", "-q", "-b", "main"]);
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-q", "-m", "before"]);
    clear(&dir);
    copy(&case.join("after"), &dir);
    dir
}

#[test]
fn oracle_suite() {
    let update = std::env::var_os("UPDATE_EXPECT").is_some();
    let mut failures = Vec::new();
    let all = cases();
    assert!(!all.is_empty(), "no conformance/oracle cases");
    for case in all {
        let name = case.file_name().unwrap().to_string_lossy().into_owned();
        let Some(accepting) = accepts(&name) else {
            failures.push(format!("{name}: not named 0NNN-name or 1NNN-name"));
            continue;
        };
        if !case.join("README").is_file() {
            failures.push(format!("{name}: no README"));
        }
        let args = std::fs::read_to_string(case.join("args"))
            .unwrap_or_else(|e| panic!("{name}: args: {e}"));
        let dir = repository(&case, &name);
        let out = isolated(&mut Command::new(env!("CARGO_BIN_EXE_agl")))
            .arg("oracle-diff")
            .args(args.lines().map(str::trim).filter(|l| !l.is_empty()))
            .current_dir(&dir)
            .output()
            .expect("run agl");
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
        let status = out.status.code().unwrap_or(-1);
        if accepting != (status == 0) {
            failures.push(format!(
                "{name}: exit status {status} does not fit the case's name"
            ));
        }
        if accepting && !stderr.is_empty() {
            failures.push(format!("{name}: stderr is not empty:\n{stderr}"));
        }
        let made = dir.to_string_lossy().into_owned();
        if stdout.contains(&made) || stderr.contains(&made) {
            failures.push(format!("{name}: the output names the scratch directory"));
        }
        let expected = case.join("expected.txt");
        let status_file = case.join("status");
        let stderr_file = case.join("stderr.txt");
        if update {
            std::fs::write(&expected, &stdout).unwrap();
            std::fs::write(&status_file, format!("{status}\n")).unwrap();
            if !accepting {
                std::fs::write(&stderr_file, &stderr).unwrap();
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
        "{} conformance/oracle failures:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
