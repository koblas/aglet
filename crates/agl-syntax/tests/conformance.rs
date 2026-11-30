//! Runs `conformance/lex/*` (spec section 15, "Conformance suite").
//!
//! Each case directory holds `input.agl` and `tokens.json`. A rejecting case
//! also holds `diagnostics.json`; an accepting case must produce none.
//! Set `UPDATE_EXPECT=1` to rewrite the expected files from current output,
//! then review the diff before committing.

use agl_syntax::{SourceFile, diag, lex, tokens_json};
use serde_json::Value;
use std::path::{Path, PathBuf};

fn suite_dir(kind: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../conformance")
        .join(kind)
}

fn cases(kind: &str) -> Vec<PathBuf> {
    let mut v: Vec<_> = std::fs::read_dir(suite_dir(kind))
        .unwrap_or_else(|e| panic!("conformance/{kind}: {e}"))
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    v.sort();
    v
}

fn pretty(v: &Value) -> String {
    let mut s = serde_json::to_string_pretty(v).expect("json");
    s.push('\n');
    s
}

fn compare(path: &Path, actual: &str, update: bool, failures: &mut Vec<String>) {
    if update {
        std::fs::write(path, actual).expect("write expected");
        return;
    }
    match std::fs::read_to_string(path) {
        Ok(expected) if expected == actual => {}
        Ok(_) => failures.push(format!("{}: differs from actual output", path.display())),
        Err(_) => failures.push(format!("{}: missing", path.display())),
    }
}

#[test]
fn lex_suite() {
    let update = std::env::var_os("UPDATE_EXPECT").is_some();
    let mut failures = Vec::new();
    let all = cases("lex");
    assert!(!all.is_empty(), "no lex conformance cases");
    for dir in all {
        let input = std::fs::read_to_string(dir.join("input.agl")).expect("input.agl");
        let file = SourceFile::new("input.agl", input);
        let lexed = lex(file.text());

        compare(
            &dir.join("tokens.json"),
            &pretty(&tokens_json(&file, &lexed.tokens)),
            update,
            &mut failures,
        );

        let mut diags = lexed.diagnostics;
        diag::sort(&mut diags);
        let diag_path = dir.join("diagnostics.json");
        let rejecting = diag_path.exists();
        if diags.is_empty() {
            if rejecting && !update {
                failures.push(format!("{}: expected diagnostics, got none", dir.display()));
            } else if rejecting {
                std::fs::remove_file(&diag_path).expect("remove");
            }
        } else if rejecting || update {
            let json = Value::Array(diags.iter().map(|d| d.to_json(&file)).collect());
            compare(&diag_path, &pretty(&json), update, &mut failures);
        } else {
            let codes: Vec<_> = diags.iter().map(|d| d.code).collect();
            failures.push(format!(
                "{}: accepting case produced {codes:?}",
                dir.display()
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} conformance failure(s):\n{}",
        failures.len(),
        failures.join("\n")
    );
}
