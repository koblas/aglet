//! Runs `conformance/check/*` (spec section 15, "Conformance suite").
//!
//! A case directory is named `NNN-name` and holds a package: `agl.toml` and
//! `src/**/*.agl`. A leading `0` makes it accepting: no diagnostics. A leading
//! `1` makes it rejecting: at least one, recorded in `diagnostics.json` as one
//! array over every file, in report order.
//!
//! Every safe fix is applied on its own and the package re-checked: the fix
//! must remove its diagnostic and add none.
//!
//! Set `UPDATE_EXPECT=1` to rewrite the expected files from current output,
//! then review the diff before committing.

// reason: a test harness; a failed read or write should stop the test.
#![allow(clippy::panic, clippy::expect_used)]

use agl_check::{FileReport, PackageSource, check_package};

use agl_syntax::Applicability;
use agl_syntax::diag::apply_edits;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn suite_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/check")
}

fn cases() -> Vec<PathBuf> {
    let mut v: Vec<_> = std::fs::read_dir(suite_dir())
        .unwrap_or_else(|e| panic!("conformance/check: {e}"))
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    v.sort();
    v
}

/// Every `.agl` file under `dir/src`, as (package-relative path, bytes).
fn read_package(dir: &Path) -> PackageSource {
    fn walk(base: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(base, &p, out);
            } else if p.extension().is_some_and(|x| x == "agl") {
                let rel = p.strip_prefix(base).expect("under base");
                let rel = rel
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join("/");
                out.push((rel, std::fs::read(&p).expect("read source")));
            }
        }
    }
    let mut files = Vec::new();
    walk(dir, &dir.join("src"), &mut files);
    files.sort();
    PackageSource {
        manifest: std::fs::read(dir.join("agl.toml")).unwrap_or_default(),
        files,
    }
}

fn to_json(reports: &[FileReport]) -> Value {
    Value::Array(
        reports
            .iter()
            .flat_map(|r| r.diagnostics.iter().map(|d| d.to_json(&r.file)))
            .collect(),
    )
}

fn pretty(v: &Value) -> String {
    let mut s = serde_json::to_string_pretty(v).expect("json");
    s.push('\n');
    s
}

/// (file, code) → count.
fn census(reports: &[FileReport]) -> BTreeMap<(String, &'static str), usize> {
    let mut m = BTreeMap::new();
    for r in reports {
        for d in &r.diagnostics {
            *m.entry((r.file.name().to_string(), d.code)).or_default() += 1;
        }
    }
    m
}

/// Applies each safe fix alone and checks that it removes exactly its own
/// diagnostic.
fn check_fixes(
    name: &str,
    pkg: &PackageSource,
    reports: &[FileReport],
    failures: &mut Vec<String>,
) {
    let before = census(reports);
    for r in reports {
        for d in &r.diagnostics {
            for f in d
                .fixes
                .iter()
                .filter(|f| f.applicability == Applicability::Safe)
            {
                let fixed_text = apply_edits(r.file.text(), &f.edits);
                let mut fixed = pkg.clone();
                let fname = r.file.name();
                if fname == "agl.toml" {
                    fixed.manifest = fixed_text.into_bytes();
                } else {
                    for (p, bytes) in &mut fixed.files {
                        if p == fname {
                            *bytes = fixed_text.clone().into_bytes();
                        }
                    }
                }
                let mut expected = before.clone();
                let key = (fname.to_string(), d.code);
                if let Some(n) = expected.get_mut(&key) {
                    *n -= 1;
                }
                expected.retain(|_, n| *n > 0);
                let after = census(&check_package(fixed).files);
                if after != expected {
                    failures.push(format!(
                        "{name}: safe fix {:?} for {} in {fname}: expected {expected:?}, got {after:?}",
                        f.title, d.code
                    ));
                }
            }
        }
    }
}

#[test]
fn check_suite() {
    let update = std::env::var_os("UPDATE_EXPECT").is_some();
    let mut failures = Vec::new();
    let all = cases();
    assert!(!all.is_empty(), "no check conformance cases");
    for dir in all {
        let name = dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let rejecting = match name.chars().next() {
            Some('0') => false,
            Some('1') => true,
            _ => {
                failures.push(format!(
                    "{name}: case names start with 0 (accept) or 1 (reject)"
                ));
                continue;
            }
        };
        let pkg = read_package(&dir);
        let report = check_package(pkg.clone());
        if !report.internal.is_empty() {
            failures.push(format!("{name}: internal errors {:?}", report.internal));
        }
        let reports = report.files;
        let empty = reports.iter().all(|r| r.diagnostics.is_empty());
        let diag_path = dir.join("diagnostics.json");
        match (rejecting, empty) {
            (false, true) => {
                if diag_path.exists() {
                    failures.push(format!("{name}: accepting case has a diagnostics.json"));
                }
            }
            (false, false) => {
                failures.push(format!(
                    "{name}: accepting case produced {:?}",
                    census(&reports)
                ));
            }
            (true, true) => failures.push(format!("{name}: rejecting case produced nothing")),
            (true, false) => {
                let actual = pretty(&to_json(&reports));
                if update {
                    std::fs::write(&diag_path, &actual).expect("write expected");
                } else {
                    match std::fs::read_to_string(&diag_path) {
                        Ok(e) if e == actual => {}
                        Ok(_) => failures.push(format!("{name}: diagnostics.json differs")),
                        Err(_) => failures.push(format!("{name}: diagnostics.json missing")),
                    }
                }
                check_fixes(&name, &pkg, &reports, &mut failures);
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} conformance failure(s):\n{}",
        failures.len(),
        failures.join("\n")
    );
}
