//! Runs the package check over `conformance/examples/*.agl`, each as the
//! root module of a package named by its `module` line, with its companion
//! `<name>_test.agl`, when it has one, as the module's test file. The corpus
//! is written to be clean, so any name diagnostic here is a false positive or
//! a defect in an example.

// reason: a test harness; a failed read should stop the test.
#![allow(clippy::panic, clippy::expect_used)]

use agl_check::{PackageSource, check_package};
use std::path::Path;

#[test]
fn examples_have_no_name_diagnostics() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/examples");
    let mut paths: Vec<_> = std::fs::read_dir(&dir)
        .expect("conformance/examples")
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "agl"))
        .filter(|p| {
            !p.file_stem()
                .is_some_and(|s| s.to_string_lossy().ends_with("_test"))
        })
        .collect();
    paths.sort();
    assert!(!paths.is_empty(), "no examples");
    let mut failures = Vec::new();
    for path in paths {
        let text = std::fs::read_to_string(&path).expect("read example");
        let Some(module) = text
            .lines()
            .find_map(|l| l.strip_prefix("module "))
            .map(|m| m.trim().to_string())
        else {
            failures.push(format!("{}: no module line", path.display()));
            continue;
        };
        let mut files = vec![("src/main.agl".to_string(), text.into_bytes())];
        // The program's tests, `<name>_test.agl`, sit beside it as a test
        // file of the same module (DOC-SPEC 12, design 022).
        if let Ok(tests) = std::fs::read(path.with_file_name(format!(
            "{}_test.agl",
            path.file_stem().map(|s| s.to_string_lossy()).unwrap_or_default()
        ))) {
            files.push(("src/main_test.agl".to_string(), tests));
        }
        let reports = check_package(PackageSource {
            manifest: format!("[package]\nname = \"{module}\"\n").into_bytes(),
            files,
        });
        failures.extend(
            reports
                .internal
                .iter()
                .map(|m| format!("{}: {m}", path.display())),
        );
        for r in &reports.files {
            for d in &r.diagnostics {
                failures.push(format!(
                    "{}: {}",
                    path.display(),
                    d.render(&r.file).trim_end()
                ));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} diagnostic(s):\n{}",
        failures.len(),
        failures.join("\n")
    );
}
