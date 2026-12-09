//! The `conformance/fix/` suite (DOC-SPEC 14, design 066): each case is a
//! package. `agl fix` runs on a copy of it; the copy's `src/` and `spec/`
//! trees must then equal the case's `expected/`, and its stdout and exit
//! status `stdout` and `status`. A case named `0NNN` accepts (status 0) and
//! one named `1NNN` rejects (status 1), as decision C-4 has it. An `args`
//! file gives `agl fix` more arguments, one a line.
//!
//! Set `UPDATE_EXPECT=1` to rewrite the expected files from current output,
//! then read every changed file before committing it.
//!
//! `conformance/experiment-fix/` has the same format and runs only in a build
//! with the `experiment` feature (design 672): its packages carry
//! `[bootstrap.experiment]`, which the shipped build rejects. The same build
//! runs the label round trip at the end of this file.

// reason: a test harness; a failed setup step should stop the test.
#![allow(clippy::panic, clippy::expect_used, clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The files of a case that are not part of its package.
const CASE_FILES: [&str; 4] = ["expected", "stdout", "status", "args"];

/// The case directories of `conformance/<kind>`, in name order.
fn cases(kind: &str) -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../conformance")
        .join(kind);
    let mut v: Vec<_> = std::fs::read_dir(&root)
        .unwrap_or_else(|e| panic!("conformance/{kind}: {e}"))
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
    run_fix_suite("fix");
}

/// `conformance/experiment-fix/*` (design 672): `agl fix` as the converter
/// between the three label forms.
#[cfg(feature = "experiment")]
#[test]
fn experiment_fix_suite() {
    run_fix_suite("experiment-fix");
}

fn run_fix_suite(kind: &str) {
    let update = std::env::var_os("UPDATE_EXPECT").is_some();
    let scratch = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{kind}_suite"));
    let _ = std::fs::remove_dir_all(&scratch);
    let mut failures = Vec::new();
    let all = cases(kind);
    assert!(!all.is_empty(), "no conformance/{kind} cases");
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
        "{} conformance/{kind} failures:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// The `--json` diagnostics `agl check` prints for the package in `dir`.
fn diagnostics(dir: &Path) -> Vec<serde_json::Value> {
    let out = Command::new(env!("CARGO_BIN_EXE_agl"))
        .args(["--json", "check", "."])
        .current_dir(dir)
        .output()
        .expect("run agl");
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{}: {e}: {l}", dir.display())))
        .collect()
}

fn has_safe_fix(d: &serde_json::Value) -> bool {
    d["fixes"]
        .as_array()
        .is_some_and(|fs| fs.iter().any(|f| f["applicability"] == "safe"))
}

/// DOC-SPEC 14: "A `safe` fix removes its diagnostic and cannot change the
/// meaning of code that already compiled." Over every `conformance/check/`
/// package that has a safe fix: after `agl fix`, no safe fix is left, and
/// each code is reported at most as often as before less the diagnostics of
/// that code that carried a safe fix. (Meaning is not compared: running
/// the code is the `test/` suite's.)
#[test]
fn safe_fixes_remove_their_diagnostics_across_the_check_suite() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/check");
    let scratch = Path::new(env!("CARGO_TARGET_TMPDIR")).join("fix_property");
    let _ = std::fs::remove_dir_all(&scratch);
    let mut cases: Vec<_> = std::fs::read_dir(&root)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.join("agl.toml").is_file())
        .collect();
    cases.sort();
    let mut tried = 0;
    let mut failures = Vec::new();
    for case in cases {
        let name = case.file_name().unwrap().to_string_lossy().into_owned();
        let work = scratch.join(&name);
        copy_tree(&case, &work, &["diagnostics.json"]);
        let before = diagnostics(&work);
        if !before.iter().any(has_safe_fix) {
            continue;
        }
        tried += 1;
        let out = Command::new(env!("CARGO_BIN_EXE_agl"))
            .arg("fix")
            .current_dir(&work)
            .output()
            .expect("run agl");
        if out.status.code() == Some(2) {
            failures.push(format!(
                "{name}: exit 2: {}",
                String::from_utf8_lossy(&out.stderr)
            ));
            continue;
        }
        let after = diagnostics(&work);
        let count = |ds: &[serde_json::Value]| {
            let mut m = BTreeMap::<String, usize>::new();
            for d in ds {
                *m.entry(d["code"].as_str().unwrap_or("").to_string())
                    .or_default() += 1;
            }
            m
        };
        let fixable: Vec<_> = before.iter().filter(|d| has_safe_fix(d)).cloned().collect();
        let (b, a, f) = (count(&before), count(&after), count(&fixable));
        // Each safe fix removes its own diagnostic, and adds none.
        for (code, n) in &a {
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

/// The label round trip (design 672, "`agl fix` as the converter"): changing
/// `labels`, then `agl fix`, then `agl fmt`, converts a package between the
/// three forms, and converting back restores every byte.
#[cfg(feature = "experiment")]
mod label_round_trip {
    use super::{cases, copy_tree, package_files};
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    const RULES: [&str; 3] = ["today", "always", "first"];

    /// The rule a manifest names, `today` when it has no experiment table.
    fn rule_of(manifest: &str) -> &'static str {
        let value = manifest
            .lines()
            .find_map(|l| l.trim().strip_prefix("labels = "))
            .map_or("today", |v| v.trim().trim_matches('"'));
        RULES
            .into_iter()
            .find(|r| *r == value)
            .unwrap_or_else(|| panic!("unknown label rule {value:?}"))
    }

    /// Rewrites the package's manifest to select `rule`. The experiment
    /// table, when the manifest has one, must be its last table: what
    /// follows the table's header is dropped.
    fn set_rule(dir: &Path, rule: &str) {
        let path = dir.join("agl.toml");
        let text = std::fs::read_to_string(&path).unwrap();
        let base = text.split("[bootstrap.experiment]").next().unwrap_or("");
        let table = format!("[bootstrap.experiment]\nlabels = \"{rule}\"\n");
        std::fs::write(&path, format!("{}\n\n{table}", base.trim_end())).unwrap();
    }

    /// Converts the package to `rule` as the design note says to, and returns
    /// its files. An error when a step fails or `agl check` is not clean after.
    fn convert(dir: &Path, rule: &str) -> Result<BTreeMap<String, String>, String> {
        set_rule(dir, rule);
        for step in ["fix", "fmt", "check"] {
            let out = Command::new(env!("CARGO_BIN_EXE_agl"))
                .arg(step)
                .current_dir(dir)
                .output()
                .expect("run agl");
            if !out.status.success() {
                return Err(format!(
                    "`agl {step}` under `{rule}` exits {:?}:\n{}{}",
                    out.status.code(),
                    String::from_utf8_lossy(&out.stdout),
                    String::from_utf8_lossy(&out.stderr)
                ));
            }
        }
        Ok(package_files(dir))
    }

    /// A-B-A, A-C-A and B-C-B, where A is the form the package is written in
    /// and B and C are the other two. Returns whether a conversion changed
    /// any file, so a corpus with no call in it is noticed.
    fn round_trip(work: &Path) -> Result<bool, String> {
        let own = rule_of(&std::fs::read_to_string(work.join("agl.toml")).unwrap());
        let (b, c) = match own {
            "today" => ("always", "first"),
            "always" => ("today", "first"),
            _ => ("today", "always"),
        };
        let original = package_files(work);
        let same = |what: &str, want: &BTreeMap<String, String>, got: &BTreeMap<String, String>| {
            if let Some(rel) = got.keys().find(|rel| !want.contains_key(*rel)) {
                return Err(format!("{what}: {rel} is a file the package did not have"));
            }
            match want.iter().find(|(rel, text)| got.get(*rel) != Some(*text)) {
                None => Ok(()),
                Some((rel, text)) => Err(format!(
                    "{what}: {rel} did not come back\n--- before\n{text}--- after\n{}",
                    got.get(rel).map_or("", String::as_str)
                )),
            }
        };
        // Convertible means clean and canonical under its own rule.
        let settled = convert(work, own)?;
        same(&format!("not canonical under `{own}`"), &original, &settled)?;
        let in_b = convert(work, b)?;
        same(&format!("{own}-{b}-{own}"), &original, &convert(work, own)?)?;
        let in_c = convert(work, c)?;
        same(&format!("{own}-{c}-{own}"), &original, &convert(work, own)?)?;
        convert(work, b)?;
        convert(work, c)?;
        same(&format!("{b}-{c}-{b}"), &in_b, &convert(work, b)?)?;
        Ok(in_b != original || in_c != original)
    }

    /// Runs the round trip over a copy of each package, named for the report.
    fn check_all(scratch: &str, packages: &[(String, PathBuf)]) {
        let scratch = Path::new(env!("CARGO_TARGET_TMPDIR")).join(scratch);
        let _ = std::fs::remove_dir_all(&scratch);
        let (mut failures, mut changed) = (Vec::new(), 0);
        for (name, package) in packages {
            let work = scratch.join(name);
            copy_tree(package, &work, &[]);
            match round_trip(&work) {
                Ok(c) => changed += usize::from(c),
                Err(e) => failures.push(format!("{name}: {e}")),
            }
        }
        assert!(
            failures.is_empty(),
            "{} package(s) do not round-trip:\n{}",
            failures.len(),
            failures.join("\n")
        );
        assert!(changed > 0, "no conversion changed any file");
    }

    /// Every reference solution and hidden test of `g1/tasks`, which are
    /// written under today's rule. The tasks are read, never rewritten.
    #[test]
    fn g1_tasks_round_trip() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../g1/tasks");
        let mut packages: Vec<(String, PathBuf)> = std::fs::read_dir(&root)
            .unwrap_or_else(|e| panic!("g1/tasks: {e}"))
            .flatten()
            .map(|e| {
                (
                    e.file_name().to_string_lossy().into_owned(),
                    e.path().join("agl"),
                )
            })
            .filter(|(_, p)| p.is_dir())
            .collect();
        packages.sort();
        assert!(!packages.is_empty(), "no g1 tasks");
        check_all("label_round_trip_g1", &packages);
    }

    /// The converted tree of every accepting `experiment-fix` case: clean
    /// under the case's own rule, so convertible from it.
    #[test]
    fn fix_cases_round_trip() {
        let scratch = Path::new(env!("CARGO_TARGET_TMPDIR")).join("label_round_trip_staging");
        let _ = std::fs::remove_dir_all(&scratch);
        let mut packages = Vec::new();
        for case in cases("experiment-fix") {
            let name = case.file_name().unwrap().to_string_lossy().into_owned();
            if super::case_status(&name) != Some(0) {
                continue;
            }
            let staged = scratch.join(&name);
            copy_tree(&case.join("expected"), &staged, &[]);
            std::fs::copy(case.join("agl.toml"), staged.join("agl.toml")).unwrap();
            packages.push((name, staged));
        }
        check_all("label_round_trip_cases", &packages);
    }
}
