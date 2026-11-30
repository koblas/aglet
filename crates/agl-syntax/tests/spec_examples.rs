//! Parses every example in `conformance/spec-examples/` (spec section 15,
//! "Conformance suite"), extracted from the specification by
//! `.claude/scripts/spec-examples.py`.
//!
//! `manifest.json` gives each example's entry point (`file`, `items` or
//! `stmts`). An example that produces diagnostics must be listed in
//! `known-defects.json` with the reason; a listed example that parses
//! cleanly fails, so the list cannot go stale.
//!
//! Each example is also formatted with its manifest root (design 003,
//! F-14): the output must pass the self-check and be idempotent, and the
//! example must be a fixed point unless `fmt-defects.json` lists it with
//! the reason. A listed example that is a fixed point fails, as does one
//! listed in `known-defects.json` (it does not parse) but not here.

// reason: a test harness; a failed read should stop the test.
#![allow(clippy::panic, clippy::expect_used)]

use agl_syntax::fmt::{FmtError, format_parsed};
use agl_syntax::{Parsed, Root, SourceFile, parse_file, parse_items, parse_root, parse_stmts};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/spec-examples")
}

fn read_json(name: &str) -> BTreeMap<String, Value> {
    let text = std::fs::read_to_string(dir().join(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn parse(entry: &str, src: &str) -> Parsed {
    match entry {
        "file" => parse_file(src),
        "items" => parse_items(src),
        "stmts" => parse_stmts(src),
        other => panic!("unknown entry point {other:?}"),
    }
}

#[test]
fn spec_examples_parse() {
    let manifest = read_json("manifest.json");
    let defects = read_json("known-defects.json");
    assert!(!manifest.is_empty(), "no spec examples");
    let mut failures = Vec::new();
    for key in defects.keys() {
        if !manifest.contains_key(key) {
            failures.push(format!("{key}: in known-defects.json but not in manifest"));
        }
    }
    for (n, info) in &manifest {
        let entry = info.get("entry").and_then(Value::as_str).unwrap_or("");
        let text = std::fs::read_to_string(dir().join(format!("{n}.agl"))).expect("example file");
        let file = SourceFile::new(format!("{n}.agl"), text);
        let parsed = parse(entry, file.text());
        let listed = defects.contains_key(n);
        match (parsed.diagnostics.is_empty(), listed) {
            (true, false) | (false, true) => {}
            (true, true) => failures.push(format!(
                "{n}: parses cleanly but is listed in known-defects.json; remove it"
            )),
            (false, false) => {
                let at = info.get("section").and_then(Value::as_str).unwrap_or("?");
                let msgs: Vec<_> = parsed.diagnostics.iter().map(|d| d.render(&file)).collect();
                failures.push(format!("{n} ({at}, entry {entry}):\n{}", msgs.join("")));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} spec example failure(s):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

fn root(entry: &str) -> Root {
    match entry {
        "file" => Root::File,
        "items" => Root::Items,
        "stmts" => Root::Stmts,
        other => panic!("unknown entry point {other:?}"),
    }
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

#[test]
fn spec_examples_format() {
    let manifest = read_json("manifest.json");
    let unparsed = read_json("known-defects.json");
    let defects = read_json("fmt-defects.json");
    let mut failures = Vec::new();
    let mut fixed = Vec::new();
    for key in defects.keys() {
        if !manifest.contains_key(key) {
            failures.push(format!("{key}: in fmt-defects.json but not in manifest"));
        }
    }
    for (n, info) in &manifest {
        let entry = info.get("entry").and_then(Value::as_str).unwrap_or("");
        let text = std::fs::read_to_string(dir().join(format!("{n}.agl"))).expect("example file");
        let r = root(entry);
        let listed = defects.contains_key(n);
        let out = match format_parsed(&text, &parse_root(&text, r), r) {
            Ok(out) => out,
            Err(FmtError::Syntax(_)) => {
                if !unparsed.contains_key(n) || !listed {
                    failures.push(format!(
                        "{n}: not formatted (syntax errors); list it in both defect files"
                    ));
                }
                continue;
            }
            Err(FmtError::Internal(m)) => {
                failures.push(format!("{n}: internal error: {m}"));
                continue;
            }
        };
        match format_parsed(&out, &parse_root(&out, r), r) {
            Ok(again) if again == out => {}
            Ok(again) => {
                failures.push(format!("{n}: not idempotent, {}", first_diff(&again, &out)))
            }
            Err(e) => failures.push(format!("{n}: formatting the output: {e:?}")),
        }
        match (out == text, listed) {
            (true, false) => fixed.push(n.clone()),
            (false, true) => {}
            (true, true) => failures.push(format!(
                "{n}: is a fixed point but is listed in fmt-defects.json; remove it"
            )),
            (false, false) => failures.push(format!(
                "{n}: not a fixed point, {}",
                first_diff(&out, &text)
            )),
        }
    }
    eprintln!("spec examples that are fixed points: {}", fixed.join(" "));
    assert!(
        failures.is_empty(),
        "{} spec example fmt failure(s):\n{}",
        failures.len(),
        failures.join("\n")
    );
}
