//! Runs `conformance/api/*` (design 026, decision C-5): `agl api` and its
//! interface files.
//!
//! A case directory is named `XNNN-name` and holds a package (`agl.toml`,
//! `src/**/*.agl`, `spec/**/*.agl`) with its committed `src/**/api.agli`
//! files. A leading `0` makes it accepting: the package checks clean and
//! `agl api --check` passes, so the committed files are exactly what
//! `agl api` writes. A leading `1` makes it rejecting: the check reports
//! diagnostics or `--check` finds stale files, recorded in `expected.json`.
//! A case with a `before/` directory, holding interface files as an
//! earlier revision committed them at the same paths, also records
//! `agl api --diff`'s label and changes in `diff.json`.
//!
//! Set `UPDATE_EXPECT=1` to rewrite the expected files (an accepting case's
//! `api.agli` files included) from current output, then review the diff.

// reason: a test harness; a failed read or write should stop the test.
#![allow(clippy::panic, clippy::expect_used)]

use agl_check::api::{ApiFile, check, diff, stale};
use agl_check::{PackageSource, api_package};
use agl_syntax::Applicability;
use agl_syntax::diag::apply_edits;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn suite_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/api")
}

/// Every file under `dir` whose name passes `keep`, as (path relative to
/// `base` with `/`, bytes), sorted.
fn files_under(base: &Path, dir: &Path, keep: &dyn Fn(&Path) -> bool) -> Vec<(String, Vec<u8>)> {
    fn walk(
        base: &Path,
        dir: &Path,
        keep: &dyn Fn(&Path) -> bool,
        out: &mut Vec<(String, Vec<u8>)>,
    ) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(base, &p, keep, out);
            } else if keep(&p) {
                let rel = p.strip_prefix(base).expect("under base");
                let rel = rel
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join("/");
                out.push((rel, std::fs::read(&p).expect("read file")));
            }
        }
    }
    let mut out = Vec::new();
    walk(base, dir, keep, &mut out);
    out.sort();
    out
}

fn read_package(dir: &Path) -> PackageSource {
    let agl = |p: &Path| p.extension().is_some_and(|x| x == "agl");
    let mut files = files_under(dir, &dir.join("src"), &agl);
    files.extend(files_under(dir, &dir.join("spec"), &agl));
    files.retain(|(path, _)| agl_check::is_source_path(path));
    PackageSource {
        manifest: std::fs::read(dir.join("agl.toml")).unwrap_or_default(),
        files,
    }
}

/// The `api.agli` files under `base/src`, with paths relative to `base`.
fn interface_files(base: &Path) -> Vec<ApiFile> {
    let named = |p: &Path| p.file_name().is_some_and(|n| n == "api.agli");
    files_under(base, &base.join("src"), &named)
        .into_iter()
        .map(|(path, bytes)| ApiFile {
            path,
            text: String::from_utf8(bytes).expect("utf-8 interface file"),
        })
        .collect()
}

fn pretty(v: &Value) -> String {
    let mut s = serde_json::to_string_pretty(v).expect("json");
    s.push('\n');
    s
}

/// Compares `actual` with the file at `path`, or writes it when updating.
fn expect_file(name: &str, path: &Path, actual: &str, update: bool, failures: &mut Vec<String>) {
    if update {
        std::fs::write(path, actual).expect("write expected");
        return;
    }
    let file = path.file_name().map(|f| f.to_string_lossy().into_owned());
    match std::fs::read_to_string(path) {
        Ok(e) if e == actual => {}
        Ok(_) => failures.push(format!("{name}: {} differs", file.unwrap_or_default())),
        Err(_) => failures.push(format!("{name}: {} missing", file.unwrap_or_default())),
    }
}

#[test]
fn api_suite() {
    let update = std::env::var_os("UPDATE_EXPECT").is_some();
    let mut failures = Vec::new();
    let mut cases: Vec<PathBuf> = std::fs::read_dir(suite_dir())
        .unwrap_or_else(|e| panic!("conformance/api: {e}"))
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    cases.sort();
    assert!(!cases.is_empty(), "no api conformance cases");
    for dir in cases {
        let name = dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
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
        let (report, files) = api_package(read_package(&dir));
        let files = files.unwrap_or_default();
        if !report.internal.is_empty() {
            failures.push(format!("{name}: internal errors {:?}", report.internal));
        }
        let mut diags: Vec<Value> = report
            .files
            .iter()
            .flat_map(|r| r.diagnostics.iter().map(|d| d.to_json(&r.file)))
            .collect();
        let committed = interface_files(&dir);
        let checked = diags.is_empty();
        let stale_list = if checked {
            stale(&files, &committed)
        } else {
            Vec::new()
        };
        let e0930 = if checked {
            check(&files, &committed)
        } else {
            Vec::new()
        };
        // Each E0930 fix must leave exactly what `agl api` writes.
        for r in &e0930 {
            for d in &r.diagnostics {
                for f in d
                    .fixes
                    .iter()
                    .filter(|f| f.applicability == Applicability::Safe)
                {
                    let fixed = apply_edits(r.file.text(), &f.edits);
                    let want = files.iter().find(|e| e.path == r.file.name());
                    if want.map(|w| w.text.as_str()) != Some(fixed.as_str()) {
                        failures.push(format!(
                            "{name}: `package-interface-stale` fix for {} is wrong",
                            r.file.name()
                        ));
                    }
                }
            }
        }
        diags.extend(
            e0930
                .iter()
                .flat_map(|r| r.diagnostics.iter().map(|d| d.to_json(&r.file))),
        );
        let expected_json = dir.join("expected.json");
        if rejecting {
            if diags.is_empty() {
                failures.push(format!("{name}: rejecting case produced nothing"));
            }
            let actual = pretty(&Value::Array(diags));
            expect_file(&name, &expected_json, &actual, update, &mut failures);
        } else {
            if expected_json.exists() {
                failures.push(format!("{name}: accepting case has an expected.json"));
            }
            if !checked {
                failures.push(format!("{name}: accepting case reported {diags:?}"));
            } else if update {
                for (path, why) in &stale_list {
                    let full = dir.join(path);
                    match why {
                        agl_check::api::Stale::Orphan => {
                            std::fs::remove_file(&full).expect("remove orphan");
                        }
                        _ => {
                            let f = files.iter().find(|f| &f.path == path).expect("listed");
                            std::fs::write(&full, &f.text).expect("write api.agli");
                        }
                    }
                }
            } else if !diags.is_empty() {
                failures.push(format!("{name}: interface files stale: {stale_list:?}"));
            }
        }
        let before = dir.join("before");
        if before.is_dir() {
            let (label, changes) = diff::classify(&interface_files(&before), &files);
            let list: Vec<Value> = changes
                .iter()
                .map(|c| json!({ "module": c.module, "item": c.key, "change": c.kind.as_str() }))
                .collect();
            let actual = pretty(&json!({ "label": label.as_str(), "changes": list }));
            expect_file(
                &name,
                &dir.join("diff.json"),
                &actual,
                update,
                &mut failures,
            );
        }
    }
    assert!(
        failures.is_empty(),
        "{} api conformance failure(s):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// A case's kind digit, `0` (accept) or `1` (reject), when its name has the
/// form `XNNN-name` (decision C-4).
fn case_class(name: &str) -> Option<char> {
    let b = name.as_bytes();
    let well_formed = b.len() > 5
        && b.get(..4).is_some_and(|d| d.iter().all(u8::is_ascii_digit))
        && b.get(4) == Some(&b'-');
    b.first()
        .filter(|&&c| well_formed && matches!(c, b'0' | b'1'))
        .map(|&c| char::from(c))
}
