//! The formatter sweep (design 003, "Errors and recovery"): every accepting
//! `conformance/parse` input and every `conformance/fmt` input and expected
//! file, parsed as files as their harnesses do, and every spec example, with
//! its manifest root. For each source and for
//! every char-boundary prefix of it, `format` must not panic and must not
//! return `Internal`; where it returns `Ok`, the output is a fixed point.
//! A source that parses cleanly must format.
//!
//! A mutation pass then rewrites each source in a few fixed ways (a comment
//! after every line, a comment line before every line, a break after every
//! `,`, lines joined after an opener or `,`, and longer names). A mutant
//! that has syntax errors is skipped; any other must format without an
//! `Internal` error, to a fixed point.

// reason: a test harness; a failed read should stop the test.
#![allow(clippy::panic, clippy::expect_used)]

use agl_syntax::fmt::{FmtError, format_parsed};
use agl_syntax::{Root, TokenKind, lex, parse_root};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn conformance() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance")
}

/// A source to sweep.
struct Source {
    name: String,
    text: String,
    root: Root,
    /// It parses cleanly, so it must format: false only for a spec example
    /// listed in `known-defects.json`.
    clean: bool,
}

fn read_json(path: &Path) -> BTreeMap<String, Value> {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn sources() -> Vec<Source> {
    let mut out = Vec::new();
    let mut dirs: Vec<_> = std::fs::read_dir(conformance().join("parse"))
        .expect("conformance/parse")
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_dir()
                && p.file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with('0'))
        })
        .collect();
    dirs.sort();
    for d in dirs {
        let text = std::fs::read_to_string(d.join("input.agl")).expect("input.agl");
        out.push(Source {
            name: d.display().to_string(),
            text,
            root: Root::File,
            clean: true,
        });
    }
    let mut cases: Vec<_> = std::fs::read_dir(conformance().join("fmt"))
        .expect("conformance/fmt")
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    cases.sort();
    for d in cases {
        // `conformance_fmt` checks which whole cases format (120 does not).
        for file in ["input.agl", "expected.agl"] {
            let text = std::fs::read_to_string(d.join(file)).expect("fmt case file");
            out.push(Source {
                name: d.join(file).display().to_string(),
                text,
                root: Root::File,
                clean: false,
            });
        }
    }
    let examples = conformance().join("spec-examples");
    let manifest = read_json(&examples.join("manifest.json"));
    let unparsed = read_json(&examples.join("known-defects.json"));
    for (n, info) in manifest {
        let root = match info.get("entry").and_then(Value::as_str) {
            Some("file") => Root::File,
            Some("items") => Root::Items,
            Some("stmts") => Root::Stmts,
            other => panic!("{n}: unknown entry point {other:?}"),
        };
        let text = std::fs::read_to_string(examples.join(format!("{n}.agl"))).expect("example");
        out.push(Source {
            clean: !unparsed.contains_key(&n),
            name: format!("spec example {n}"),
            text,
            root,
        });
    }
    out
}

fn fmt(src: &str, root: Root) -> Result<String, FmtError> {
    format_parsed(src, &parse_root(src, root), root)
}

/// Checks one text; `must_format` says it parses cleanly.
fn check(name: &str, src: &str, root: Root, must_format: bool, fails: &mut Vec<String>) {
    match fmt(src, root) {
        Ok(out) => match fmt(&out, root) {
            Ok(again) if again == out => {}
            Ok(_) => fails.push(format!("{name}: not idempotent")),
            Err(e) => fails.push(format!("{name}: formatting the output: {e:?}")),
        },
        Err(FmtError::Internal(m)) => fails.push(format!("{name}: internal error: {m}")),
        Err(FmtError::Syntax(_)) if must_format => {
            fails.push(format!("{name}: does not format"));
        }
        Err(FmtError::Syntax(_)) => {}
    }
}

#[test]
fn sweep_sources_and_their_prefixes() {
    let all = sources();
    assert!(!all.is_empty(), "no sources");
    let mut fails = Vec::new();
    let mut prefixes = 0usize;
    for s in &all {
        check(&s.name, &s.text, s.root, s.clean, &mut fails);
        for (i, _) in s.text.char_indices() {
            if let Some(prefix) = s.text.get(..i) {
                prefixes += 1;
                let name = format!("{} prefix {i}", s.name);
                check(&name, prefix, s.root, false, &mut fails);
            }
        }
    }
    eprintln!("swept {} sources and {prefixes} prefixes", all.len());
    let total = fails.len();
    fails.truncate(40);
    assert!(
        fails.is_empty(),
        "{total} sweep failure(s), first 40:\n{}",
        fails.join("\n")
    );
}

/// The fixed rewrites of the mutation pass, each named.
fn mutants(src: &str) -> Vec<(&'static str, String)> {
    let trailing: String = src.lines().map(|l| format!("{l} // m\n")).collect();
    let leading: String = src
        .lines()
        .map(|l| {
            let indent = l.len() - l.trim_start().len();
            format!("{}// m\n{l}\n", " ".repeat(indent))
        })
        .collect();
    let split = src.replace(", ", ",\n");
    let mut joined = String::with_capacity(src.len());
    let mut lines = src.lines().peekable();
    while let Some(l) = lines.next() {
        joined.push_str(l);
        let opener = l.ends_with(['(', '[', ',']) && !l.contains("//");
        match lines.peek() {
            Some(next) if opener => {
                joined.push(' ');
                joined.push_str(next.trim_start());
                lines.next();
                joined.push('\n');
            }
            _ => joined.push('\n'),
        }
    }
    let mut longer = String::with_capacity(src.len() * 2);
    let mut at = 0usize;
    for t in lex(src)
        .tokens
        .iter()
        .filter(|t| t.kind == TokenKind::Lower)
    {
        let end = t.span.end as usize;
        if let Some(part) = src.get(at..end) {
            longer.push_str(part);
            longer.push_str("_abcdefghijklmnopqrstuvwxyz");
            at = end;
        }
    }
    longer.push_str(src.get(at..).unwrap_or(""));
    vec![
        ("trailing comments", trailing),
        ("comment lines", leading),
        ("split after commas", split),
        ("joined lines", joined),
        ("longer names", longer),
    ]
}

#[test]
fn sweep_mutants() {
    let all = sources();
    let mut fails = Vec::new();
    let mut formatted = 0usize;
    for s in &all {
        for (what, text) in mutants(&s.text) {
            let name = format!("{} ({what})", s.name);
            match fmt(&text, s.root) {
                Ok(out) => {
                    formatted += 1;
                    match fmt(&out, s.root) {
                        Ok(again) if again == out => {}
                        Ok(_) => fails.push(format!("{name}: not idempotent")),
                        Err(e) => fails.push(format!("{name}: formatting the output: {e:?}")),
                    }
                }
                Err(FmtError::Internal(m)) => fails.push(format!("{name}: internal error: {m}")),
                Err(FmtError::Syntax(_)) => {}
            }
        }
    }
    eprintln!("formatted {formatted} mutants of {} sources", all.len());
    let total = fails.len();
    fails.truncate(40);
    assert!(
        fails.is_empty(),
        "{total} mutant failure(s), first 40:\n{}",
        fails.join("\n")
    );
}
