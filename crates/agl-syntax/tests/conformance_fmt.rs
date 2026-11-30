//! Runs `conformance/fmt/*` (spec section 14 formatter, section 15
//! "Conformance suite"; design note `docs/design/003-formatter.md`).
//!
//! Each case holds `input.agl` and `expected.agl`. A `0xx` case is already
//! canonical (`expected == input`) and `agl check` reports nothing. A `1xx`
//! case is not: `check_file` reports exactly one E0010, recorded in
//! `diagnostics.json`. A case whose input has syntax errors is not formatted:
//! `format` returns `Syntax`, its `expected.agl` equals its input, and its
//! `diagnostics.json` holds the parse errors and no E0010.
//!
//! On every case: `format(input) == expected`, `format(expected) ==
//! expected`, and applying the E0010 fix to the input gives `expected`.
//! Failures are collected so one bad case does not hide the others.
//!
//! `UPDATE_EXPECT=1` rewrites `diagnostics.json`, but only for a case whose
//! formatted output already equals `expected.agl`, so a wrong fix is never
//! blessed.

// reason: a test harness; a failed read or write should stop the test.
#![allow(clippy::panic, clippy::expect_used)]

use agl_syntax::diag::apply_edits;
use agl_syntax::fmt::{FmtError, check_file, format};
use agl_syntax::{Diagnostic, SourceFile};
use serde_json::Value;
use std::path::{Path, PathBuf};

fn cases() -> Vec<PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/fmt");
    let mut v: Vec<_> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("conformance/fmt: {e}"))
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    v.sort();
    v
}

fn diag_json(file: &SourceFile, diags: &[Diagnostic]) -> String {
    let json = Value::Array(diags.iter().map(|d| d.to_json(file)).collect());
    let mut s = serde_json::to_string_pretty(&json).expect("json");
    s.push('\n');
    s
}

/// The first line where `a` and `b` differ, for failure messages.
fn first_diff(a: &str, b: &str) -> String {
    let (al, bl): (Vec<_>, Vec<_>) = (a.lines().collect(), b.lines().collect());
    for i in 0..al.len().max(bl.len()) {
        let (x, y) = (al.get(i), bl.get(i));
        if x != y {
            return format!("line {}: got {:?}, expected {:?}", i + 1, x, y);
        }
    }
    "line endings differ".to_string()
}

fn fmt_err(e: &FmtError) -> String {
    match e {
        FmtError::Syntax(d) => format!(
            "syntax errors: {:?}",
            d.iter().map(|d| d.code).collect::<Vec<_>>()
        ),
        FmtError::Internal(m) => format!("internal error: {m}"),
    }
}

/// Runs one case; returns its failures.
fn run_case(dir: &Path, update: bool) -> Vec<String> {
    let mut fails = Vec::new();
    let name = dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let accepting = match name.chars().next() {
        Some('0') => true,
        Some('1') => false,
        _ => return vec![format!("{name}: case names start with 0 or 1")],
    };
    let Ok(input) = std::fs::read_to_string(dir.join("input.agl")) else {
        return vec![format!("{name}: input.agl missing")];
    };
    let Ok(expected) = std::fs::read_to_string(dir.join("expected.agl")) else {
        return vec![format!("{name}: expected.agl missing")];
    };
    if accepting && input != expected {
        fails.push(format!(
            "{name}: accepting case, but expected.agl differs from input.agl"
        ));
    }

    let formatted = format(&input);
    let output_ok = match &formatted {
        Ok(out) if *out == expected => true,
        Ok(out) => {
            fails.push(format!(
                "{name}: format(input) {}",
                first_diff(out, &expected)
            ));
            false
        }
        Err(FmtError::Syntax(_)) => {
            if input != expected {
                fails.push(format!(
                    "{name}: input has syntax errors, so expected.agl must equal it"
                ));
            }
            true
        }
        Err(e) => {
            fails.push(format!("{name}: format(input): {}", fmt_err(e)));
            false
        }
    };
    let syntax_case = matches!(formatted, Err(FmtError::Syntax(_)));
    if !syntax_case {
        match format(&expected) {
            Ok(out) if out == expected => {}
            Ok(out) => fails.push(format!(
                "{name}: format(expected) {}",
                first_diff(&out, &expected)
            )),
            Err(e) => fails.push(format!("{name}: format(expected): {}", fmt_err(&e))),
        }
    }

    let diags = match check_file(&input) {
        Ok(d) => d,
        Err(e) => {
            fails.push(format!("{name}: check_file: {}", fmt_err(&e)));
            return fails;
        }
    };
    let e0010: Vec<&Diagnostic> = diags.iter().filter(|d| d.code == "E0010").collect();
    let diag_path = dir.join("diagnostics.json");
    if accepting {
        if !diags.is_empty() {
            let codes: Vec<_> = diags.iter().map(|d| d.code).collect();
            fails.push(format!("{name}: accepting case reports {codes:?}"));
        }
        if diag_path.exists() {
            fails.push(format!("{name}: accepting case has a diagnostics.json"));
        }
        return fails;
    }
    if syntax_case {
        if !e0010.is_empty() || diags.is_empty() {
            fails.push(format!(
                "{name}: a syntax-error case reports parse errors and no E0010"
            ));
        }
    } else {
        if e0010.len() != 1 || diags.len() != 1 {
            let codes: Vec<_> = diags.iter().map(|d| d.code).collect();
            fails.push(format!("{name}: expected exactly one E0010, got {codes:?}"));
        }
        for d in &e0010 {
            let edits: Vec<_> = d.fixes.iter().flat_map(|f| f.edits.clone()).collect();
            let fixed = apply_edits(&input, &edits);
            if fixed != expected {
                fails.push(format!(
                    "{name}: applying the E0010 fix {}",
                    first_diff(&fixed, &expected)
                ));
            }
        }
    }
    let file = SourceFile::new("input.agl", input.clone());
    let actual = diag_json(&file, &diags);
    if update {
        if output_ok {
            std::fs::write(&diag_path, &actual).expect("write diagnostics.json");
        } else {
            fails.push(format!(
                "{name}: diagnostics.json not blessed: output differs from expected.agl"
            ));
        }
    } else {
        match std::fs::read_to_string(&diag_path) {
            Ok(s) if s == actual => {}
            Ok(_) => fails.push(format!(
                "{}: differs from actual output",
                diag_path.display()
            )),
            Err(_) => fails.push(format!("{}: missing", diag_path.display())),
        }
    }
    fails
}

#[test]
fn fmt_suite() {
    let update = std::env::var_os("UPDATE_EXPECT").is_some();
    let all = cases();
    assert!(!all.is_empty(), "no fmt conformance cases");
    let mut failures = Vec::new();
    let mut passed = Vec::new();
    for dir in &all {
        let fails = run_case(dir, update);
        if fails.is_empty() {
            passed.push(
                dir.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            );
        }
        failures.extend(fails);
    }
    eprintln!(
        "fmt cases passing ({} of {}): {}",
        passed.len(),
        all.len(),
        passed.join(" ")
    );
    assert!(
        failures.is_empty(),
        "{} fmt conformance failure(s):\n{}",
        failures.len(),
        failures.join("\n")
    );
}
