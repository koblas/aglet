//! The `conformance/fix/` suite (DOC-SPEC 14, design 066): each case is a
//! package. `agl fix` runs on a copy of it; the copy's `src/` and `spec/`
//! trees must then equal the case's `expected/`, and its stdout and exit
//! status `stdout` and `status`. A case named `0NNN` accepts (status 0) and
//! one named `1NNN` rejects (status 1), as decision C-4 has it. An `args`
//! file gives `agl fix` more arguments, one a line.
//!
//! Set `UPDATE_EXPECT=1` to rewrite the expected files from current output,
//! then read every changed file before committing it.

// reason: a test harness; a failed setup step should stop the test.
#![allow(clippy::panic, clippy::expect_used, clippy::unwrap_used)]

use agl::driver;
use agl::fix::FixEnd;
use agl_syntax::{Applicability, Diagnostic};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The files of a case that are not part of its package.
const CASE_FILES: [&str; 4] = ["expected", "stdout", "status", "args"];

fn cases() -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/fix");
    let mut v: Vec<_> = std::fs::read_dir(&root)
        .unwrap_or_else(|e| panic!("conformance/fix: {e}"))
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    v.sort();
    v
}

/// The exit status a case's name promises (C-4).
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

fn copy_tree(from: &Path, to: &Path, skip: &[&str]) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let name = e.file_name();
        if skip.iter().any(|s| name == *s) {
            continue;
        }
        let (src, dst) = (e.path(), to.join(&name));
        if src.is_dir() {
            copy_tree(&src, &dst, &[]);
        } else {
            std::fs::copy(&src, &dst).unwrap();
        }
    }
}

/// Every file under `root/src` and `root/spec`, by path relative to `root`.
fn package_files(root: &Path) -> BTreeMap<String, String> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, String>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let path = e.path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                let rel = path.strip_prefix(root).unwrap().to_string_lossy();
                let rel = rel.replace('\\', "/");
                out.insert(rel, std::fs::read_to_string(&path).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    for top in ["src", "spec"] {
        walk(root, &root.join(top), &mut out);
    }
    out
}

#[test]
fn fix_suite() {
    let update = std::env::var_os("UPDATE_EXPECT").is_some();
    let scratch = Path::new(env!("CARGO_TARGET_TMPDIR")).join("fix_suite");
    let _ = std::fs::remove_dir_all(&scratch);
    let mut failures = Vec::new();
    let all = cases();
    assert!(!all.is_empty(), "no conformance/fix cases");
    for case in all {
        let name = case.file_name().unwrap().to_string_lossy().into_owned();
        let Some(want_status) = case_status(&name) else {
            failures.push(format!("{name}: not named 0NNN-name or 1NNN-name"));
            continue;
        };
        let work = scratch.join(&name);
        copy_tree(&case, &work, &CASE_FILES);
        let args = std::fs::read_to_string(case.join("args")).unwrap_or_default();
        let out = Command::new(env!("CARGO_BIN_EXE_agl"))
            .arg("fix")
            .args(args.lines().map(str::trim).filter(|l| !l.is_empty()))
            .current_dir(&work)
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
        let got = package_files(&work);
        let expected = case.join("expected");
        if update {
            let _ = std::fs::remove_dir_all(&expected);
            for (rel, text) in &got {
                let path = expected.join(rel);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, text).unwrap();
            }
            std::fs::write(case.join("stdout"), &stdout).unwrap();
            std::fs::write(case.join("status"), format!("{status}\n")).unwrap();
            continue;
        }
        let want = package_files(&expected);
        if want.is_empty() {
            failures.push(format!("{name}: no expected/ tree"));
        }
        for (rel, text) in &want {
            match got.get(rel) {
                Some(g) if g == text => {}
                Some(g) => failures.push(format!(
                    "{name}: {rel} differs\n--- expected\n{text}--- actual\n{g}"
                )),
                None => failures.push(format!("{name}: {rel} is missing after agl fix")),
            }
        }
        for rel in got.keys().filter(|r| !want.contains_key(*r)) {
            failures.push(format!("{name}: {rel} is not in expected/"));
        }
        let want_out = std::fs::read_to_string(case.join("stdout")).unwrap_or_default();
        if want_out != stdout {
            failures.push(format!(
                "{name}: stdout differs\n--- expected\n{want_out}--- actual\n{stdout}"
            ));
        }
        let pinned = std::fs::read_to_string(case.join("status")).unwrap_or_default();
        if pinned.trim() != status.to_string() {
            failures.push(format!(
                "{name}: status file says {}, actual {status}",
                pinned.trim()
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} conformance/fix failures:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// The cases of `format-element-copy-redundant` are whole programs: each
/// prints the same before `agl fix` and after it.
#[test]
fn an_item_changed_in_place_prints_the_same() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/fix");
    let scratch = Path::new(env!("CARGO_TARGET_TMPDIR")).join("fix_in_place");
    let _ = std::fs::remove_dir_all(&scratch);
    let run = |dir: &Path| {
        let out = Command::new(env!("CARGO_BIN_EXE_agl"))
            .arg("run")
            .current_dir(dir)
            .output()
            .expect("run agl");
        assert!(out.status.success(), "{}: {out:?}", dir.display());
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    for name in ["0031-element-copy", "0032-element-copy-review"] {
        let case = root.join(name);
        let fixed = scratch.join(name);
        copy_tree(&case.join("expected"), &fixed, &[]);
        std::fs::copy(case.join("agl.toml"), fixed.join("agl.toml")).unwrap();
        let before = run(&case);
        assert!(!before.is_empty(), "{name} prints nothing");
        assert_eq!(before, run(&fixed), "{name}");
    }
}

/// The diagnostics `agl check` gives the package in `dir`.
fn diagnostics(dir: &Path) -> Vec<Diagnostic> {
    let src = driver::read_package(dir, &dir.join("agl.toml")).expect("read the package");
    let build = driver::load_with_dependencies(dir, src).expect("read its dependencies");
    let report = agl_check::build::check_build(build);
    let files = report.files.into_iter();
    files.flat_map(|f| f.diagnostics).collect()
}

fn has_safe_fix(d: &Diagnostic) -> bool {
    d.fixes
        .iter()
        .any(|f| f.applicability == Applicability::Safe)
}

/// Whether the case's `diagnostics.json` has a safe fix. `agl-check`'s own
/// suite holds that file to what the checker reports, so the cases without
/// one need no check here.
fn lists_a_safe_fix(case: &Path) -> bool {
    let text = std::fs::read_to_string(case.join("diagnostics.json")).unwrap_or_default();
    text.contains("\"applicability\": \"safe\"")
}

/// DOC-SPEC 14: "A `safe` fix removes its diagnostic and cannot change the
/// meaning of code that already compiled." Over every `conformance/check/`
/// package that has a safe fix: after `agl fix`, no safe fix is left, and
/// each code is reported at most as often as before less the diagnostics of
/// that code that carried a safe fix. A package with an old `impl` block is
/// not checked until the block is gone, so there only the codes
/// reported before are counted. (Meaning is not compared: running the code is the `test/`
/// suite's.) The command itself is [`fix_suite`]'s: this runs what it runs, in
/// this process.
#[test]
fn safe_fixes_remove_their_diagnostics_across_the_check_suite() {
    // The checker recurses: the stack `agl` gives it.
    std::thread::Builder::new()
        .stack_size(agl_interp::STACK_SIZE)
        .spawn(safe_fixes_remove_their_diagnostics)
        .unwrap()
        .join()
        .unwrap();
}

fn safe_fixes_remove_their_diagnostics() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/check");
    let scratch = Path::new(env!("CARGO_TARGET_TMPDIR")).join("fix_property");
    let _ = std::fs::remove_dir_all(&scratch);
    let mut cases: Vec<_> = std::fs::read_dir(&root)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.join("agl.toml").is_file() && lists_a_safe_fix(p))
        .collect();
    cases.sort();
    let mut tried = 0;
    let mut failures = Vec::new();
    for case in cases {
        let name = case.file_name().unwrap().to_string_lossy().into_owned();
        let work = scratch.join(&name);
        copy_tree(&case, &work, &["diagnostics.json"]);
        // Names the case if the checker panics; shown only on a failure.
        eprintln!("{name}");
        let before = diagnostics(&work);
        if !before.iter().any(has_safe_fix) {
            failures.push(format!("{name}: no safe fix, but diagnostics.json has one"));
            continue;
        }
        tried += 1;
        match agl::fix::fix(&work, false).end {
            // What `agl fix` ends with status 2 for: the formatter failed on
            // the fixed text.
            FixEnd::Settled(report) => {
                failures.extend(report.internal.iter().map(|m| format!("{name}: {m}")));
            }
            FixEnd::Unsettled => {
                failures.push(format!("{name}: the fixes never settle"));
                continue;
            }
            FixEnd::Failed(why) => {
                failures.push(format!("{name}: {}", why.join("; ")));
                continue;
            }
        }
        let after = diagnostics(&work);
        let count = |ds: &[Diagnostic]| {
            let mut m = BTreeMap::<&str, usize>::new();
            for d in ds {
                *m.entry(d.code).or_default() += 1;
            }
            m
        };
        let fixable: Vec<_> = before.iter().filter(|d| has_safe_fix(d)).cloned().collect();
        let (b, a, f) = (count(&before), count(&after), count(&fixable));
        // Each safe fix removes its own diagnostic, and adds none. An old
        // `impl` block is a syntax error, so a first pass that reports one
        // checked nothing: what `agl fix` uncovers behind the block was there
        // before, and only the codes the first pass had can be compared.
        let unchecked = b.contains_key("syntax-impl-block-forbidden");
        for (code, n) in &a {
            if unchecked && !b.contains_key(code) {
                continue;
            }
            let allowed = b.get(code).copied().unwrap_or(0) - f.get(code).copied().unwrap_or(0);
            if *n > allowed {
                failures.push(format!(
                    "{name}: {code} reported {n} times after agl fix, at most {allowed} expected"
                ));
            }
        }
        if after.iter().any(has_safe_fix) {
            failures.push(format!("{name}: a safe fix is left after agl fix"));
        }
    }
    assert!(tried > 0, "no check case has a safe fix");
    assert!(
        failures.is_empty(),
        "{} safe-fix failures:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
