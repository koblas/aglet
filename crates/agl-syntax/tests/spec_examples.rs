//! Parses every example in `conformance/spec-examples/` (spec section 15,
//! "Conformance suite"), extracted from the specification by
//! `.claude/scripts/spec-examples.py`.
//!
//! `manifest.json` gives each example's entry point (`file`, `items` or
//! `stmts`). An example that produces diagnostics must be listed in
//! `known-defects.json` with the reason; a listed example that parses
//! cleanly fails, so the list cannot go stale.

// reason: a test harness; a failed read should stop the test.
#![allow(clippy::panic, clippy::expect_used)]

use agl_syntax::{Parsed, SourceFile, parse_file, parse_items, parse_stmts};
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
