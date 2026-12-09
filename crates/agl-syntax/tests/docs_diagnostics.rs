//! Renders the diagnostic reference pages of the documentation site,
//! `docs/toolchain/diagnostics/<area>.md`, from the registry (`codes::ALL`),
//! and compares each with the file on disk, so the pages cannot drift from
//! `agl explain`. `UPDATE_EXPECT=1` writes the pages instead.
//!
//! Order: areas as `AREAS` lists them, which is the order of the Areas table in
//! `docs/toolchain/diagnostics.md`; within an area, names in registry order.
//!
//! Registry prose is copied, not rewritten. Outside code spans, `&` and `<`
//! become entities and `\ * _ [ ] { }` take a backslash, so Markdown shows them
//! as written. A paragraph is one line (a newline inside one is an error), and
//! a leading `-`, `+`, `>`, `#`, or the `.` or `)` after a leading number,
//! takes a backslash, so no line can start a list, a quote or a heading. Text
//! inside backticks is left alone.

// reason: a test harness; a failed read or write should stop the test.
#![allow(clippy::panic, clippy::expect_used)]

use agl_syntax::codes::{ALL, CodeInfo};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

const REGENERATE: &str = "UPDATE_EXPECT=1 cargo test -p agl-syntax --test docs_diagnostics";

/// Each area and what it covers, worded to follow "The `<area>` area covers ".
/// Keep in step with the Areas table in `docs/toolchain/diagnostics.md`.
const AREAS: &[(&str, &str)] = &[
    (
        "lex",
        "tokens: strings, numbers, identifiers, whitespace, encoding",
    ),
    ("format", "a file that `agl fmt` would change"),
    (
        "syntax",
        "the grammar: delimiters, ranges, loop labels, declarations",
    ),
    ("match", "patterns, exhaustiveness and `guard let`"),
    (
        "name",
        "modules, items, visibility, shadowing, unused bindings, deprecation",
    ),
    ("import", "imports, aliases and cycles"),
    ("type", "types, bounds, `impl`s, refinements and constants"),
    (
        "call",
        "calls, arguments, `?`, unused values and union methods",
    ),
    ("closure", "what a closure may capture"),
    ("capability", "where a capability or task may be stored"),
    (
        "resource",
        "linearity: resources finished, given away or lent",
    ),
    ("task", "channels and `Locked` contents"),
    ("select", "`select` arms and guards"),
    ("contract", "`requires`, `ensures` and interval proofs"),
    ("test", "test files, `test_` functions and simulation"),
    ("package", "`agl.toml`, `agl.lock` and `api.agli`"),
    (
        "foreign",
        "foreign idioms ([catalog](../../language/omissions.md#foreign-idioms)) and foreign code",
    ),
];

/// The area of a diagnostic name: its first word.
fn area_of(name: &str) -> &str {
    name.split('-').next().unwrap_or(name)
}

/// `text` with the characters Markdown would read as markup escaped, outside
/// code spans. A code span opens with a run of backticks and closes with a run
/// of the same length. `Err` when a span is never closed.
fn escape(text: &str) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if c == '`' {
            let run = rest.len() - rest.trim_start_matches('`').len();
            let (ticks, after) = rest.split_at(run);
            let Some(close) = closing_run(after, run) else {
                return Err(format!("a code span is never closed in: {text}"));
            };
            let (span, tail) = after.split_at(close + run);
            out.push_str(ticks);
            out.push_str(span);
            rest = tail;
            continue;
        }
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '\\' | '*' | '_' | '[' | ']' | '{' | '}' => {
                out.push('\\');
                out.push(c);
            }
            _ => out.push(c),
        }
        rest = rest.get(c.len_utf8()..).unwrap_or("");
    }
    Ok(out)
}

/// The byte offset in `text` of the first run of exactly `run` backticks.
fn closing_run(text: &str, run: usize) -> Option<usize> {
    let mut at = 0;
    while let Some(found) = text.get(at..).and_then(|t| t.find('`')) {
        let start = at + found;
        let tail = text.get(start..).unwrap_or("");
        let len = tail.len() - tail.trim_start_matches('`').len();
        if len == run {
            return Some(start);
        }
        at = start + len;
    }
    None
}

/// `text` with a backslash before a leading mark that would start a list, a
/// quote or a heading: `-`, `+`, `>`, `#`, or the `.` or `)` after a leading
/// run of digits.
fn escape_leading(text: &str) -> String {
    let digits = text.len() - text.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let (number, rest) = text.split_at(digits);
    let marks: &[char] = if digits == 0 {
        &['-', '+', '>', '#']
    } else {
        &['.', ')']
    };
    if rest.starts_with(marks) {
        format!("{number}\\{rest}")
    } else {
        text.to_string()
    }
}

/// One paragraph of registry text as Markdown: markup escaped, and an
/// `Example:` or `Fix:` label turned into a bold run-in label. `Err` when the
/// paragraph spans lines: joining them would hide a label on a later line.
fn paragraph(raw: &str) -> Result<String, String> {
    let text = raw.trim();
    if text.contains('\n') {
        return Err(format!(
            "a paragraph spans lines; put a blank line between paragraphs: {text:?}"
        ));
    }
    for (label, shown) in [("Example:", "**Example.**"), ("Fix:", "**Fix.**")] {
        if let Some(body) = text.strip_prefix(label) {
            return Ok(format!("{shown} {}", escape(body.trim_start())?));
        }
    }
    Ok(escape_leading(&escape(text)?))
}

/// The section for one diagnostic.
fn section(info: &CodeInfo, errors: &mut Vec<String>) -> String {
    let name = info.code;
    let mut out = format!("## `{name}` {{ #{name} }}\n\n");
    let paragraphs = std::iter::once(info.summary)
        .chain(info.explain.split("\n\n"))
        .filter(|p| !p.trim().is_empty());
    for raw in paragraphs {
        match paragraph(raw) {
            Ok(text) => {
                out.push_str(&text);
                out.push_str("\n\n");
            }
            Err(e) => errors.push(format!("{name}: {e}\n")),
        }
    }
    if info.provisional {
        out.push_str(
            "**Provisional.** The specification has not assigned this name; aglet did. \
             See [Provisional names](../diagnostics.md#provisional-names).\n\n",
        );
    }
    let _ = writeln!(out, "**Look it up.** `agl explain {name}`");
    out
}

/// The page for one area, or `None` when the registry has no name in it.
fn page(
    area: &str,
    covers: &str,
    registry: &[CodeInfo],
    errors: &mut Vec<String>,
) -> Option<String> {
    let entries: Vec<&CodeInfo> = registry
        .iter()
        .filter(|c| area_of(c.code) == area)
        .collect();
    if entries.is_empty() {
        return None;
    }
    let count = match entries.len() {
        1 => "1 diagnostic".to_string(),
        n => format!("{n} diagnostics"),
    };
    let mut out = format!(
        "<!-- Generated from the diagnostic registry by \
         crates/agl-syntax/tests/docs_diagnostics.rs. Do not edit: run {REGENERATE} -->\n\n\
         # `{area}` diagnostics\n\n\
         The `{area}` area covers {covers}. It has {count}. Each entry is the text \
         `agl explain` prints. [Diagnostics](../diagnostics.md) explains names and areas.\n"
    );
    for info in entries {
        out.push('\n');
        out.push_str(&section(info, errors));
    }
    Some(out)
}

/// Where `want` and `found` first differ: the line number and both lines.
fn first_difference(want: &str, found: &str) -> Option<String> {
    let show =
        |line: Option<&str>| line.map_or("the end of the file".to_string(), |l| format!("{l:?}"));
    let (mut want, mut found) = (want.split('\n'), found.split('\n'));
    let mut number = 1;
    loop {
        match (want.next(), found.next()) {
            (None, None) => return None,
            (w, f) if w == f => number += 1,
            (w, f) => {
                return Some(format!(
                    "line {number}: expected {}, found {}",
                    show(w),
                    show(f)
                ));
            }
        }
    }
}

/// Whether a file in `docs/toolchain/diagnostics/` is one the check owns:
/// Markdown, and not a dotfile such as `.DS_Store`.
fn is_page_name(name: &str) -> bool {
    name.ends_with(".md") && !name.starts_with('.')
}

/// The pages `registry` renders to, by file name, and every way the docs
/// disagree with them. `index` is `docs/toolchain/diagnostics.md`, `nav` is
/// `mkdocs.yml`, and `on_disk` maps each name in `docs/toolchain/diagnostics/`
/// to its text.
fn check(
    registry: &[CodeInfo],
    areas: &[(&str, &str)],
    index: &str,
    nav: &str,
    on_disk: &BTreeMap<String, String>,
) -> (Vec<(String, String)>, Vec<String>) {
    let mut errors = Vec::new();
    for info in registry {
        let area = area_of(info.code);
        if !areas.iter().any(|(a, _)| *a == area) {
            errors.push(format!(
                "{}: area `{area}` is not in AREAS (and the Areas table)\n",
                info.code
            ));
        }
    }

    let mut pages = Vec::new();
    for (area, covers) in areas {
        let file = format!("{area}.md");
        let Some(want) = page(area, covers, registry, &mut errors) else {
            errors.push(format!("AREAS lists `{area}`, which has no diagnostics\n"));
            continue;
        };
        if !index.contains(&format!("(diagnostics/{file})")) {
            errors.push(format!(
                "docs/toolchain/diagnostics.md does not link to diagnostics/{file}\n"
            ));
        }
        if !nav.contains(&format!("toolchain/diagnostics/{file}")) {
            errors.push(format!(
                "mkdocs.yml does not list toolchain/diagnostics/{file}; add it to the nav \
                 after toolchain/diagnostics.md\n"
            ));
        }
        match on_disk.get(&file) {
            None => errors.push(format!(
                "docs/toolchain/diagnostics/{file} is missing; run {REGENERATE}\n"
            )),
            Some(found) => {
                if let Some(at) = first_difference(&want, found) {
                    errors.push(format!(
                        "docs/toolchain/diagnostics/{file} is stale at {at}; run {REGENERATE}\n"
                    ));
                }
            }
        }
        pages.push((file, want));
    }

    for name in on_disk.keys().filter(|n| is_page_name(n)) {
        if !pages.iter().any(|(file, _)| file == name) {
            errors.push(format!(
                "docs/toolchain/diagnostics/{name} is not a page for an area with \
                 diagnostics; delete it\n"
            ));
        }
    }
    (pages, errors)
}

/// Each name in `dir` with its text; the text is empty for a file that is not a
/// page or cannot be read as text.
fn read_pages(dir: &Path) -> BTreeMap<String, String> {
    let mut on_disk = BTreeMap::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries {
            let name = entry.expect("directory entry").file_name();
            let name = name.to_string_lossy().into_owned();
            let text = if is_page_name(&name) {
                std::fs::read_to_string(dir.join(&name)).unwrap_or_default()
            } else {
                String::new()
            };
            on_disk.insert(name, text);
        }
    }
    on_disk
}

#[test]
fn diagnostic_pages_match_the_registry() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let root = repo.join("docs/toolchain");
    let dir = root.join("diagnostics");
    let index = std::fs::read_to_string(root.join("diagnostics.md")).expect("diagnostics.md");
    let nav = std::fs::read_to_string(repo.join("mkdocs.yml")).expect("mkdocs.yml");

    let (pages, mut errors) = check(ALL, AREAS, &index, &nav, &read_pages(&dir));
    if std::env::var_os("UPDATE_EXPECT").is_some() {
        std::fs::create_dir_all(&dir).expect("create docs/toolchain/diagnostics");
        for (file, text) in &pages {
            std::fs::write(dir.join(file), text).expect("write page");
        }
        errors = check(ALL, AREAS, &index, &nav, &read_pages(&dir)).1;
    }
    assert!(errors.is_empty(), "diagnostic pages:\n{}", errors.join(""));
}

#[test]
fn escape_leaves_code_spans_alone() {
    assert_eq!(
        escape("a `List<T>` of <T> and {x} or ``a`b`` *").as_deref(),
        Ok("a `List<T>` of &lt;T> and \\{x\\} or ``a`b`` \\*")
    );
    assert!(escape("an open `span").is_err());
}

#[test]
fn escape_covers_every_special_character() {
    assert_eq!(
        escape("a & b < c > d \\ e * f _ g [h] {i} # - + 1.").as_deref(),
        Ok("a &amp; b &lt; c > d \\\\ e \\* f \\_ g \\[h\\] \\{i\\} # - + 1.")
    );
}

#[test]
fn paragraph_labels_and_escapes() {
    let cases = [
        ("Example: `a<b` & c", "**Example.** `a<b` &amp; c"),
        ("  Fix: use *b*  ", "**Fix.** use \\*b\\*"),
        ("Fix: - not a list", "**Fix.** - not a list"),
        ("plain text", "plain text"),
        ("See the Fix: below", "See the Fix: below"),
        ("- x", "\\- x"),
        ("+ x", "\\+ x"),
        ("> x", "\\> x"),
        ("# x", "\\# x"),
        ("1. x", "1\\. x"),
        ("12) x", "12\\) x"),
        ("2024 was", "2024 was"),
        ("[x] y", "\\[x\\] y"),
    ];
    for (raw, want) in cases {
        assert_eq!(paragraph(raw).as_deref(), Ok(want), "paragraph({raw:?})");
    }
    assert!(paragraph("Example: a\nFix: b").is_err());
    assert!(paragraph("one\ntwo").is_err());
}

const ENTRY: CodeInfo = CodeInfo {
    code: "lex-thing",
    summary: "A thing.",
    explain: "The rule.\n\nFix: do it.",
    provisional: false,
};
const INDEX: &str = "[lex](diagnostics/lex.md)";
const NAV: &str = "- \"lex\": toolchain/diagnostics/lex.md";

/// The errors `check` reports with `files` on disk, joined; a file whose text
/// is `None` holds the page as rendered.
fn errors_for(
    registry: &[CodeInfo],
    areas: &[(&str, &str)],
    index: &str,
    nav: &str,
    files: &[(&str, Option<&str>)],
) -> String {
    let (pages, _) = check(registry, areas, index, nav, &BTreeMap::new());
    let rendered = |name: &str| {
        pages
            .iter()
            .find(|(file, _)| file == name)
            .map(|(_, text)| text.clone())
            .unwrap_or_default()
    };
    let on_disk = files
        .iter()
        .map(|(name, text)| {
            (
                name.to_string(),
                text.map_or_else(|| rendered(name), str::to_string),
            )
        })
        .collect();
    check(registry, areas, index, nav, &on_disk).1.join("")
}

#[test]
fn check_accepts_matching_docs_and_ignores_other_files() {
    let areas = [("lex", "tokens")];
    let files = [
        ("lex.md", None),
        (".DS_Store", Some("")),
        ("notes.txt", Some("")),
    ];
    assert_eq!(errors_for(&[ENTRY], &areas, INDEX, NAV, &files), "");
}

#[test]
fn check_reports_each_disagreement() {
    let lex = [("lex", "tokens")];
    let page = [("lex.md", None)];
    let other = CodeInfo {
        code: "zzz-thing",
        ..ENTRY
    };
    let cases: [(String, &str); 7] = [
        (
            errors_for(&[ENTRY, other], &lex, INDEX, NAV, &page),
            "zzz-thing: area `zzz` is not in AREAS",
        ),
        (
            errors_for(
                &[ENTRY],
                &[("lex", "tokens"), ("type", "types")],
                INDEX,
                NAV,
                &page,
            ),
            "AREAS lists `type`, which has no diagnostics",
        ),
        (
            errors_for(
                &[ENTRY],
                &lex,
                INDEX,
                NAV,
                &[("lex.md", None), ("old.md", Some(""))],
            ),
            "diagnostics/old.md is not a page for an area with diagnostics",
        ),
        (
            errors_for(&[ENTRY], &lex, "", NAV, &page),
            "diagnostics.md does not link to diagnostics/lex.md",
        ),
        (
            errors_for(&[ENTRY], &lex, INDEX, "", &page),
            "mkdocs.yml does not list toolchain/diagnostics/lex.md; add it to the nav",
        ),
        (
            errors_for(&[ENTRY], &lex, INDEX, NAV, &[]),
            "diagnostics/lex.md is missing",
        ),
        (
            errors_for(
                &[ENTRY],
                &lex,
                INDEX,
                NAV,
                &[("lex.md", Some("<!-- old -->\n"))],
            ),
            "lex.md is stale at line 1: expected \"<!-- Generated",
        ),
    ];
    for (errors, want) in cases {
        assert!(errors.contains(want), "want {want:?} in:\n{errors}");
    }
    let split = CodeInfo {
        explain: "Example: a\nFix: b",
        ..ENTRY
    };
    let errors = errors_for(&[split], &lex, INDEX, NAV, &page);
    assert!(
        errors.contains("lex-thing: a paragraph spans lines"),
        "{errors}"
    );
}

#[test]
fn first_difference_names_the_line() {
    assert_eq!(first_difference("a\nb\n", "a\nb\n"), None);
    assert_eq!(
        first_difference("a\nb\n", "a\nc\n").as_deref(),
        Some("line 2: expected \"b\", found \"c\"")
    );
    assert_eq!(
        first_difference("a\n", "a").as_deref(),
        Some("line 2: expected \"\", found the end of the file")
    );
}
