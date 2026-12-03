//! Runs `conformance/lex/*` (spec section 15, "Conformance suite").
//!
//! A case directory is named `XNNN-name`. A leading `0` makes it accepting: it
//! must produce no diagnostics. A leading `1` makes it rejecting: it must
//! produce at least one, recorded in `diagnostics.json`. Every case holds
//! `input.agl` and `tokens.json`, and every input must lex losslessly.
//!
//! Set `UPDATE_EXPECT=1` to rewrite the expected files from current output,
//! then review the diff before committing. Updating never changes whether a
//! case accepts or rejects.

// reason: a test harness; a failed read or write should stop the test.
#![allow(clippy::panic, clippy::expect_used)]

mod case_name;
use case_name::case_class;

use agl_syntax::{SourceFile, Token, lex, load_source, tokens_json};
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

/// Tokens are in order and do not overlap, `Eof` closes the input, and the
/// bytes between tokens are only spaces, tabs and carriage returns.
fn lossless(file: &SourceFile, tokens: &[Token]) -> Result<(), String> {
    let text = file.text();
    let mut at = 0usize;
    for t in tokens {
        let (start, end) = (t.span.start as usize, t.span.end as usize);
        if start < at {
            return Err(format!("token at byte {start} overlaps the previous one"));
        }
        let gap = text.get(at..start).ok_or("gap is not on char boundaries")?;
        if let Some(c) = gap.chars().find(|c| !matches!(c, ' ' | '\t' | '\r')) {
            return Err(format!("{c:?} at byte {at}..{start} belongs to no token"));
        }
        at = end;
    }
    match tokens.last() {
        Some(t) if t.kind.name() == "eof" && t.span.start as usize == text.len() => Ok(()),
        _ => Err("token stream does not end with Eof at the end of input".into()),
    }
}

#[test]
fn lex_suite() {
    let update = std::env::var_os("UPDATE_EXPECT").is_some();
    let mut failures = Vec::new();
    let all = cases("lex");
    assert!(!all.is_empty(), "no lex conformance cases");
    for dir in all {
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
        let bytes = std::fs::read(dir.join("input.agl")).expect("input.agl");
        let (file, load_error) = load_source("input.agl", bytes);
        let (tokens, mut diags) = match load_error {
            Some(d) => (Vec::new(), vec![d]),
            None => {
                let lexed = lex(file.text());
                if let Err(e) = lossless(&file, &lexed.tokens) {
                    failures.push(format!("{name}: not lossless: {e}"));
                }
                (lexed.tokens, lexed.diagnostics)
            }
        };
        agl_syntax::diag::sort(&mut diags);

        compare(
            &dir.join("tokens.json"),
            &pretty(&tokens_json(&file, &tokens)),
            update,
            &mut failures,
        );

        let diag_path = dir.join("diagnostics.json");
        match (rejecting, diags.is_empty()) {
            (false, true) => {
                if diag_path.exists() {
                    failures.push(format!("{name}: accepting case has a diagnostics.json"));
                }
            }
            (false, false) => {
                let codes: Vec<_> = diags.iter().map(|d| d.code).collect();
                failures.push(format!("{name}: accepting case produced {codes:?}"));
            }
            (true, true) => failures.push(format!("{name}: rejecting case produced nothing")),
            (true, false) => {
                let json = Value::Array(diags.iter().map(|d| d.to_json(&file)).collect());
                compare(&diag_path, &pretty(&json), update, &mut failures);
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
