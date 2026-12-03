//! Parses every program in `conformance/examples/`: fifty small programs ported
//! from Go by Example and Rust by Example, used as test cases for core language
//! functionality.
//!
//! `manifest.json` records each program's origin (`source`, `title`, `url`), the
//! features it exercises, and its expected standard output for when the
//! interpreter can run it. Each file starts with a comment that names the same
//! URL, so the port can be checked against the intent of the original. A program
//! that produces diagnostics must be listed in `known-defects.json` with the
//! reason; a listed program that parses cleanly fails, so the list cannot go stale.
//! A program that parses cleanly must also be in canonical form (DOC-SPEC 14):
//! run `agl fmt conformance/examples` after editing one.

// reason: a test harness; a failed read should stop the test.
#![allow(clippy::panic, clippy::expect_used)]

use agl_syntax::fmt::format;
use agl_syntax::{SourceFile, parse_file};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/examples")
}

fn read_json(name: &str) -> BTreeMap<String, Value> {
    let text = std::fs::read_to_string(dir().join(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{name}: {e}"))
}

/// The text after `prefix` on `line`, when there is some.
fn field<'a>(line: &'a str, prefix: &str) -> Option<&'a str> {
    line.strip_prefix(prefix)
        .map(str::trim)
        .filter(|rest| !rest.is_empty())
}

/// Problems with one example's provenance. The header must open with
/// `// Origin: <site>, "<title>"`, give the manifest's url on the next line,
/// and state the original's intent and the port's adaptation.
fn provenance_problems(name: &str, text: &str, info: &Value) -> Vec<String> {
    let mut problems = Vec::new();
    let get = |key: &str| info.get(key).and_then(Value::as_str).unwrap_or("");
    let (source, title, url) = (get("source"), get("title"), get("url"));
    let site = match source {
        "go-by-example" => "Go by Example",
        "rust-by-example" => "Rust by Example",
        other => {
            problems.push(format!("{name}: unknown source {other:?}"));
            ""
        }
    };
    if title.is_empty() || url.is_empty() {
        problems.push(format!("{name}: manifest entry needs a title and a url"));
    }
    let header: Vec<&str> = text.lines().take_while(|l| l.starts_with("//")).collect();
    let origin = header.first().and_then(|l| field(l, "// Origin:"));
    let expected = format!("{site}, \"{title}\"");
    if !origin.is_some_and(|o| o.starts_with(&expected)) {
        problems.push(format!(
            "{name}: first line must be `// Origin: {expected}`"
        ));
    }
    if header.get(1).map(|l| l.trim_start_matches('/').trim()) != Some(url) {
        problems.push(format!("{name}: second line must be the url {url}"));
    }
    for prefix in ["// Intent:", "// Adaptation:"] {
        if !header.iter().any(|l| field(l, prefix).is_some()) {
            problems.push(format!("{name}: header has no non-empty `{prefix}` line"));
        }
    }
    let stdout = info.get("stdout").and_then(Value::as_array);
    if !stdout.is_some_and(|lines| !lines.is_empty() && lines.iter().all(Value::is_string)) {
        problems.push(format!(
            "{name}: expected stdout must be a non-empty list of lines"
        ));
    }
    problems
}

/// Problems with program `name`'s companion test file, `<name>_test.agl`,
/// when it has one: the program's tests (DOC-SPEC 12, design 022). It must
/// parse and be canonical.
fn companion_problems(name: &str) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(dir().join(format!("{name}_test.agl"))) else {
        return Vec::new();
    };
    let file = SourceFile::new(format!("{name}_test.agl"), text);
    let parsed = parse_file(file.text());
    if !parsed.diagnostics.is_empty() {
        let msgs: Vec<_> = parsed.diagnostics.iter().map(|d| d.render(&file)).collect();
        return vec![format!("{name}_test:\n{}", msgs.join(""))];
    }
    match format(file.text()) {
        Ok(out) if out == file.text() => Vec::new(),
        Ok(_) => vec![format!(
            "{name}_test: not in canonical form; run `agl fmt conformance/examples`"
        )],
        Err(e) => vec![format!("{name}_test: formatter failed: {e:?}")],
    }
}

#[test]
fn examples_parse_and_cite_their_origin() {
    let manifest = read_json("manifest.json");
    let defects = read_json("known-defects.json");
    assert!(!manifest.is_empty(), "no examples");
    let mut failures = Vec::new();

    for key in defects.keys() {
        if !manifest.contains_key(key) {
            failures.push(format!("{key}: in known-defects.json but not in manifest"));
        }
    }
    let entries = std::fs::read_dir(dir()).expect("examples directory");
    for entry in entries {
        let path = entry.expect("directory entry").path();
        if path.extension().is_some_and(|e| e == "agl") {
            let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
            // A companion test file belongs to the program it is named for.
            let program = stem.strip_suffix("_test").unwrap_or(stem);
            if !manifest.contains_key(program) {
                failures.push(format!("{stem}.agl: not in manifest.json"));
            }
        }
    }

    for (name, info) in &manifest {
        let Ok(text) = std::fs::read_to_string(dir().join(format!("{name}.agl"))) else {
            failures.push(format!("{name}.agl: in manifest.json but cannot be read"));
            continue;
        };
        failures.extend(provenance_problems(name, &text, info));
        let file = SourceFile::new(format!("{name}.agl"), text);
        let parsed = parse_file(file.text());
        let listed = defects.contains_key(name);
        match (parsed.diagnostics.is_empty(), listed) {
            (true, false) => match format(file.text()) {
                Ok(out) if out == file.text() => {}
                Ok(_) => failures.push(format!(
                    "{name}: not in canonical form; run `agl fmt conformance/examples`"
                )),
                Err(e) => failures.push(format!("{name}: formatter failed: {e:?}")),
            },
            (false, true) => {}
            (true, true) => failures.push(format!(
                "{name}: parses cleanly but is listed in known-defects.json; remove it"
            )),
            (false, false) => {
                let msgs: Vec<_> = parsed.diagnostics.iter().map(|d| d.render(&file)).collect();
                failures.push(format!("{name}:\n{}", msgs.join("")));
            }
        }
    }
    failures.extend(manifest.keys().flat_map(|name| companion_problems(name)));
    failures.sort();
    assert!(
        failures.is_empty(),
        "{} example failure(s):\n{}",
        failures.len(),
        failures.join("\n")
    );
}
