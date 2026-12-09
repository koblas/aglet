//! Runs `conformance/check/*` (spec section 15, "Conformance suite"), and
//! `conformance/experiment/*` in a build with the `experiment` feature.
//!
//! A case directory is named `XNNN-name` and holds a package: `agl.toml`,
//! `src/**/*.agl` and `spec/**/*.agl`. A leading `0` makes it accepting: no
//! diagnostics. A leading `1` makes it rejecting: at least one, recorded in
//! `diagnostics.json` as one array over every file, in report order.
//!
//! Every safe fix is applied on its own and the package re-checked: the fix
//! must remove its diagnostic and add none.
//!
//! Every case must check within [`CASE_LIMIT`]: a case that runs past it
//! fails instead of stalling the suite, so a hang or a blow-up on input
//! is a failure the suite reports (#170).
//!
//! Set `UPDATE_EXPECT=1` to rewrite the expected files from current output,
//! then review the diff before committing.

// reason: a test harness; a failed read or write should stop the test.
#![allow(clippy::panic, clippy::expect_used)]

use agl_check::build::{Loaded, Source, check_build, load_build};
use agl_check::{FileReport, PackageSource};

use agl_syntax::Applicability;
use agl_syntax::diag::apply_edits;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

/// The most one case may take to check, in a debug build. The slowest
/// case takes well under a second; a front end that hangs never returns.
const CASE_LIMIT: Duration = Duration::from_secs(20);

/// Checks `pkg` on its own thread, giving up after [`CASE_LIMIT`]: the
/// error says whether the check ran past it or panicked. A thread that is
/// still running is left behind; the test fails anyway.
fn check_bounded(dir: &Path, pkg: PackageSource) -> Result<agl_check::Report, String> {
    let (tx, rx) = mpsc::channel();
    let dir = dir.to_path_buf();
    std::thread::spawn(move || {
        let root_abs = dir.to_string_lossy().into_owned();
        let build = load_build(pkg, &root_abs, &mut |s, _| read_dependency(&dir, s));
        // The receiver is gone only when the case has already failed.
        let _ = tx.send(check_build(build));
    });
    rx.recv_timeout(CASE_LIMIT).map_err(|e| match e {
        mpsc::RecvTimeoutError::Timeout => format!("did not check within {CASE_LIMIT:?}"),
        mpsc::RecvTimeoutError::Disconnected => "the checker panicked".to_string(),
    })
}

fn cases(kind: &str) -> Vec<PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../conformance/{kind}"));
    let mut v: Vec<_> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("conformance/{kind}: {e}"))
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    v.sort();
    v
}

/// A path dependency of the case at `case` (decision C-7): `agl.toml` and
/// `src/**/*.agl` of a directory inside the case, else nothing. Git
/// packages are not read before step 3.
fn read_dependency(case: &Path, source: &Source) -> Option<Loaded> {
    let Source::Path(rel) = source else {
        return None;
    };
    if rel.split('/').any(|s| s == "..") || rel.starts_with('/') {
        return None;
    }
    let dir = case.join(rel);
    let mut package = read_package(&dir);
    package.files.retain(|(p, _)| p.starts_with("src/"));
    package.manifest = std::fs::read(dir.join("agl.toml")).ok()?;
    Some(Loaded {
        source: source.clone(),
        package,
        hash: None,
    })
}

/// Every `.agl` file under `dir/src` and `dir/spec`, as (package-relative
/// path, bytes).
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
    walk(dir, &dir.join("spec"), &mut files);
    files.retain(|(path, _)| agl_check::is_source_path(path));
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
    dir: &Path,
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
                let after = match check_bounded(dir, fixed) {
                    Ok(r) => census(&r.files),
                    Err(e) => {
                        failures.push(format!(
                            "{name}: safe fix {:?} for {} in {fname}: {e}",
                            f.title, d.code
                        ));
                        continue;
                    }
                };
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
    // The one case of the default build's manifest reading that the
    // experiment's build reads otherwise (design 672).
    let skip = |name: &str| cfg!(feature = "experiment") && name == "1524-labels-key-default-build";
    run_suite("check", &skip);
}

/// `conformance/experiment/*` (design 672): the same format as `check/`,
/// run only in a build with the `experiment` feature.
#[cfg(feature = "experiment")]
#[test]
fn experiment_suite() {
    run_suite("experiment", &|_| false);
}

/// Checks every case of `conformance/<kind>` but those `skip` names.
fn run_suite(kind: &str, skip: &dyn Fn(&str) -> bool) {
    let update = std::env::var_os("UPDATE_EXPECT").is_some();
    let mut failures = Vec::new();
    let all = cases(kind);
    assert!(!all.is_empty(), "no {kind} conformance cases");
    for dir in all {
        let name = dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if skip(&name) {
            continue;
        }
        let rejecting = match case_class(&name) {
            Some('0') => false,
            Some('1') => true,
            _ => {
                failures.push(format!(
                    "{name}: case names are `0NNN-name` (accept) or `1NNN-name` (reject)"
                ));
                continue;
            }
        };
        let pkg = read_package(&dir);
        let report = match check_bounded(&dir, pkg.clone()) {
            Ok(r) => r,
            Err(e) => {
                failures.push(format!("{name}: {e}"));
                continue;
            }
        };
        if !report.internal.is_empty() {
            failures.push(format!("{name}: internal errors {:?}", report.internal));
        }
        let reports = report.files;
        // The root's run reports only the root's files (decision LK-33).
        for r in &reports {
            if r.file.name().starts_with("deps/") && !r.diagnostics.is_empty() {
                failures.push(format!("{name}: a diagnostic in {}", r.file.name()));
            }
        }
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
                check_fixes(&name, &dir, &pkg, &reports, &mut failures);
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

/// A case's kind digit (the same rule as `agl-syntax/tests/case_name`), `0` (accept) or `1` (reject), when its name has
/// the form `XNNN-name`: four digits, a `-`, then a name (decision C-4).
fn case_class(name: &str) -> Option<char> {
    let b = name.as_bytes();
    let well_formed = b.len() > 5
        && b.get(..4).is_some_and(|d| d.iter().all(u8::is_ascii_digit))
        && b.get(4) == Some(&b'-');
    b.first()
        .filter(|&&c| well_formed && matches!(c, b'0' | b'1'))
        .map(|&c| char::from(c))
}

#[cfg(test)]
mod tests {
    use super::case_class;

    #[test]
    fn only_four_digit_names_have_a_kind() {
        assert_eq!(case_class("0034-x"), Some('0'));
        assert_eq!(case_class("1092-union"), Some('1'));
        assert_eq!(case_class("1034-é"), Some('1'));
        for bad in [
            "034-x", "192-x", "0034", "0034-", "2034-x", "00a4-x", "10345-x", "",
        ] {
            assert_eq!(case_class(bad), None, "{bad}");
        }
    }
}
