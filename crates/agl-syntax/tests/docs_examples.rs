//! Parses every AGL snippet in the documentation site (`docs/`, recursively),
//! so published examples cannot drift from the parser. A snippet is a fenced
//! block whose opening line starts with ```` ```rust ```` and carries
//! `title="AGL"`, with any other attributes and any indentation. One that
//! starts with `module` is parsed as a file; any other as a list of items.
//!
//! This checks syntax only. Until the checker exists, a snippet can still be
//! wrong in ways only the checker would see.

// reason: a test harness; a failed read should stop the test.
#![allow(clippy::panic, clippy::expect_used)]

use agl_syntax::{SourceFile, parse_file, parse_items};
use std::path::{Path, PathBuf};

const MARKER: &str = "title=\"AGL\"";

/// One AGL snippet: the 1-based line of its first body line, and its text.
struct Snippet {
    line: usize,
    body: String,
}

/// The AGL snippets on one page, or a message for each fence left open.
fn snippets(text: &str) -> (Vec<Snippet>, Vec<String>) {
    let mut found = Vec::new();
    let mut errors = Vec::new();
    let mut open: Option<Snippet> = None;
    for (n, raw) in text.lines().enumerate() {
        let line = raw.trim();
        match open.as_mut() {
            None => {
                if line.starts_with("```rust") && line.contains(MARKER) {
                    open = Some(Snippet {
                        line: n + 2,
                        body: String::new(),
                    });
                }
            }
            Some(_) if line == "```" => found.extend(open.take()),
            Some(snippet) => {
                snippet.body.push_str(raw);
                snippet.body.push('\n');
            }
        }
    }
    if let Some(snippet) = open {
        errors.push(format!(
            "AGL fence opened before line {} is never closed",
            snippet.line
        ));
    }
    (found, errors)
}

/// Every `.md` file under `dir`, sorted.
fn pages(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for entry in std::fs::read_dir(&d).expect("docs directory") {
            let path = entry.expect("directory entry").path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|e| e == "md") {
                out.push(path);
            }
        }
    }
    out.sort();
    out
}

#[test]
fn docs_agl_snippets_parse() {
    let docs = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs");
    let mut failures = Vec::new();
    let mut count = 0;
    for page in pages(&docs) {
        let text = std::fs::read_to_string(&page).expect("page");
        let name = page
            .strip_prefix(&docs)
            .unwrap_or(&page)
            .display()
            .to_string();
        let markers = text
            .lines()
            .filter(|l| l.trim().starts_with("```") && l.contains(MARKER))
            .count();
        let (found, errors) = snippets(&text);
        failures.extend(errors.into_iter().map(|e| format!("{name}: {e}\n")));
        if found.len() != markers {
            failures.push(format!(
                "{name}: {markers} AGL fences but {} snippets read; an AGL fence must open with ```rust\n",
                found.len()
            ));
        }
        for snippet in found {
            count += 1;
            let label = format!("{name} (snippet from line {})", snippet.line);
            let file = SourceFile::new(label, snippet.body);
            let parsed = if file.text().trim_start().starts_with("module ") {
                parse_file(file.text())
            } else {
                parse_items(file.text())
            };
            failures.extend(parsed.diagnostics.iter().map(|d| d.render(&file)));
        }
    }
    assert!(
        failures.is_empty(),
        "AGL snippets in docs/:\n{}",
        failures.join("")
    );
    assert!(
        count >= 4,
        "expected the comparison pages' AGL snippets, found {count}"
    );
}
