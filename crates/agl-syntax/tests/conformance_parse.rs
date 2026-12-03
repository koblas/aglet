//! Runs `conformance/parse/*` (spec section 15, "Conformance suite").
//!
//! A case directory is named `XNNN-name`. A leading `0` makes it accepting: it
//! must produce no diagnostics. A leading `1` makes it rejecting: it must
//! produce at least one, recorded in `diagnostics.json`. Every case holds
//! `input.agl`, parsed as a whole file, and `tree.json`, where a node is
//! `["Kind", ...children]` and a token is `"kind text"`. Every tree must be
//! lossless: its tokens, in order, are every token but `Eof`, and the bytes
//! between them are only spaces, tabs and carriage returns.
//!
//! Set `UPDATE_EXPECT=1` to rewrite the expected files from current output,
//! then review the diff before committing.

// reason: a test harness; a failed read or write should stop the test.
#![allow(clippy::panic, clippy::expect_used)]

mod case_name;
use case_name::case_class;

use agl_syntax::{Parsed, SourceFile, parse_file};
use serde_json::Value;
use std::path::{Path, PathBuf};

fn cases() -> Vec<PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/parse");
    let mut v: Vec<_> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("conformance/parse: {e}"))
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    v.sort();
    v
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

/// The tree's tokens are exactly the token list without `Eof`, in order,
/// and only spaces, tabs and CRs lie between them.
fn lossless(file: &SourceFile, p: &Parsed) -> Result<(), String> {
    let order = p.tree.token_indices();
    let expected: Vec<u32> = (0..p.tokens.len() as u32)
        .filter(|&i| {
            p.tokens
                .get(i as usize)
                .is_some_and(|t| t.kind.name() != "eof")
        })
        .collect();
    if order != expected {
        let at = order
            .iter()
            .zip(&expected)
            .position(|(a, b)| a != b)
            .unwrap_or(order.len().min(expected.len()));
        return Err(format!(
            "tree tokens differ from the token list at position {at} ({} vs {} tokens)",
            order.len(),
            expected.len()
        ));
    }
    let text = file.text();
    let mut at = 0usize;
    for &i in &order {
        let span = p
            .tokens
            .get(i as usize)
            .ok_or("token index out of range")?
            .span;
        let gap = text
            .get(at..span.start as usize)
            .ok_or("gap is not on char boundaries")?;
        if let Some(c) = gap.chars().find(|c| !matches!(c, ' ' | '\t' | '\r')) {
            return Err(format!("{c:?} at byte {at} belongs to no token"));
        }
        at = span.end as usize;
    }
    let tail = text.get(at..).unwrap_or_default();
    if tail.chars().any(|c| !matches!(c, ' ' | '\t' | '\r')) {
        return Err(format!("text after byte {at} belongs to no token"));
    }
    Ok(())
}

#[test]
fn parse_suite() {
    let update = std::env::var_os("UPDATE_EXPECT").is_some();
    let mut failures = Vec::new();
    let all = cases();
    assert!(!all.is_empty(), "no parse conformance cases");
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
        let text = std::fs::read_to_string(dir.join("input.agl")).expect("input.agl");
        let file = SourceFile::new("input.agl", text);
        let parsed = parse_file(file.text());
        if let Err(e) = lossless(&file, &parsed) {
            failures.push(format!("{name}: not lossless: {e}"));
        }
        compare(
            &dir.join("tree.json"),
            &parsed.tree.to_json(&file, &parsed.tokens),
            update,
            &mut failures,
        );

        let diags = &parsed.diagnostics;
        let diag_path = dir.join("diagnostics.json");
        match (rejecting, diags.is_empty()) {
            (false, true) => {
                if diag_path.exists() {
                    failures.push(format!("{name}: accepting case has a diagnostics.json"));
                }
            }
            (false, false) => {
                let msgs: Vec<_> = diags
                    .iter()
                    .map(|d| {
                        d.render(&file)
                            .lines()
                            .next()
                            .unwrap_or_default()
                            .to_string()
                    })
                    .collect();
                failures.push(format!("{name}: accepting case produced {msgs:#?}"));
            }
            (true, true) => failures.push(format!("{name}: rejecting case produced nothing")),
            (true, false) => {
                let json = Value::Array(diags.iter().map(|d| d.to_json(&file)).collect());
                let mut s = serde_json::to_string_pretty(&json).expect("json");
                s.push('\n');
                compare(&diag_path, &s, update, &mut failures);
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

/// Applies every fix of every rejecting case, one at a time, and parses the
/// result again: the fixed diagnostic must be gone (no diagnostic with its
/// code at its start), and there must be fewer diagnostics than before.
#[test]
fn fixes_clear_their_diagnostics() {
    let mut failures = Vec::new();
    let mut applied = 0;
    for dir in cases() {
        let name = dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if !name.starts_with('1') {
            continue;
        }
        let text = std::fs::read_to_string(dir.join("input.agl")).expect("input.agl");
        let before = parse_file(&text).diagnostics;
        for d in &before {
            for f in &d.fixes {
                let mut edits = f.edits.clone();
                edits.sort_by_key(|e| std::cmp::Reverse((e.span.start, e.span.end)));
                let mut fixed = text.clone();
                for e in &edits {
                    fixed.replace_range(e.span.start as usize..e.span.end as usize, &e.replace);
                }
                let after = parse_file(&fixed).diagnostics;
                applied += 1;
                let again = after
                    .iter()
                    .any(|a| a.code == d.code && a.span.start == d.span.start);
                if again || after.len() >= before.len() {
                    let got: Vec<_> = after
                        .iter()
                        .map(|a| format!("{}@{}", a.code, a.span.start))
                        .collect();
                    failures.push(format!("{name}: {} fix {:?} -> {got:?}", d.code, f.title));
                }
            }
        }
    }
    assert!(applied > 0, "no fixes found");
    assert!(
        failures.is_empty(),
        "{} fix failure(s) of {applied}:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
