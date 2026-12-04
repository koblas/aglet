//! The package manifest, `agl.toml` (spec section 3). Only what name
//! resolution needs is read: the package name and the dependency handles.

use agl_syntax::{Diagnostic, Keyword, SourceFile, Span};
use serde::Deserialize;
use std::collections::{BTreeMap, HashMap};
use toml::Spanned;

#[derive(Debug)]
pub(crate) struct Manifest {
    pub(crate) name: String,
    pub(crate) dependencies: Vec<String>,
    /// The handles `[grants] foreign` lists: packages that may declare
    /// foreign items (spec section 8). Read leniently: a value that is not
    /// a list of strings grants nothing.
    pub(crate) foreign: Vec<String>,
}

#[derive(Deserialize)]
struct Raw {
    package: Option<RawPackage>,
    #[serde(default)]
    dependencies: BTreeMap<Spanned<String>, toml::Value>,
    grants: Option<toml::Value>,
}

#[derive(Deserialize)]
struct RawPackage {
    name: Option<toml::Value>,
}

/// Whether `s` can be a module path segment: `[a-z_][a-z0-9_]*`, not `_`
/// alone and not a reserved word.
pub(crate) fn is_module_name(s: &str) -> bool {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) if c.is_ascii_lowercase() || c == '_' => {}
        _ => return false,
    }
    s != "_"
        && Keyword::from_word(s).is_none()
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// Reads the manifest. A manifest that cannot be read gives `None` and the
/// one E0999 that explains why; a bad handle gives E0157 and is dropped, and
/// the rest of the manifest still stands.
pub(crate) fn read(file: &SourceFile) -> (Option<Manifest>, Vec<Diagnostic>) {
    let whole = Span::new(0, 0);
    let bad = |msg: String| (None, vec![Diagnostic::error("E0999", whole, msg)]);
    // A repeated key is not TOML, so it is found and blanked first: the
    // first declaration of the handle stands (decision PK-5).
    let (text, repeated) = blank_repeated_handles(file.text());
    let raw: Raw = match toml::from_str(&text) {
        Ok(raw) => raw,
        Err(e) => {
            let span = e
                .span()
                .map_or(whole, |r| Span::new(r.start, r.end.max(r.start)));
            let d = Diagnostic::error(
                "E0999",
                span,
                format!("agl.toml is not valid: {}", e.message()),
            );
            return (None, vec![d]);
        }
    };
    let name = match raw.package.and_then(|p| p.name) {
        Some(toml::Value::String(s)) => s,
        Some(_) => return bad("`[package] name` must be a string".into()),
        None => return bad("agl.toml has no `[package] name`".into()),
    };
    if name == "std" {
        return bad(
            "package name `std` is taken by the standard library: choose another name".into(),
        );
    }
    if !is_module_name(&name) {
        return bad(format!(
            "package name `{name}` is not a module name: it must match `[a-z_][a-z0-9_]*` \
             and not be a reserved word"
        ));
    }
    let mut diags: Vec<Diagnostic> = repeated
        .into_iter()
        .map(|(span, handle)| {
            Diagnostic::error(
                "E0157",
                span,
                format!(
                    "handle `{handle}` is declared twice under `[dependencies]`; a handle is \
                     unique in its manifest"
                ),
            )
        })
        .collect();
    let mut dependencies = Vec::new();
    for (key, _) in raw.dependencies {
        let span = Span::new(key.span().start, key.span().end);
        let handle = key.into_inner();
        let why = if handle == "std" {
            Some("`std` is the standard library".to_string())
        } else if handle == name {
            Some(format!("`{name}` is this package's own name"))
        } else if !is_module_name(&handle) {
            Some(
                "a handle is a lower-case name, `[a-z_][a-z0-9_]*`, not `_` and not a reserved \
                 word"
                    .to_string(),
            )
        } else {
            None
        };
        match why {
            Some(why) => diags.push(Diagnostic::error(
                "E0157",
                span,
                format!("`{handle}` cannot be a dependency handle: {why}; choose another handle"),
            )),
            None => dependencies.push(handle),
        }
    }
    let foreign = raw
        .grants
        .as_ref()
        .and_then(|g| g.get("foreign"))
        .and_then(toml::Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    (
        Some(Manifest {
            name,
            dependencies,
            foreign,
        }),
        diags,
    )
}

/// How a handle is declared: whole (`k = …` or a `[dependencies.k]`
/// table), or a piece at a time (`k.path = …`), which may repeat.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Decl {
    Whole,
    Dotted,
}

/// The manifest text with each repeated handle blanked out, keeping every
/// offset, and the span and name of each repeat. A repeated `k = …` line is
/// blanked; a repeated `[dependencies.k]` table is blanked to the next
/// header. Lines are read one by one, which suits the manifests TOML
/// writers produce; a multi-line value is left to the TOML parser.
fn blank_repeated_handles(text: &str) -> (String, Vec<(Span, String)>) {
    let mut out = String::with_capacity(text.len());
    let mut repeated = Vec::new();
    let mut seen: HashMap<String, Decl> = HashMap::new();
    let mut in_deps = false;
    let mut blanking = false;
    let mut at = 0usize;
    // A value that runs over several lines: its continuation lines are not
    // keys, and belong to a blanked repeat when its first line was.
    let mut value = Open::default();
    let mut blank_value = false;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_start();
        let start = at + (line.len() - trimmed.len());
        at += line.len();
        let mut blank = false;
        if value.is_open() {
            value.read(line);
            blank = blank_value;
        } else if trimmed.starts_with('[') {
            blanking = false;
            let header = trimmed.trim_start_matches('[');
            in_deps = false;
            if !trimmed.starts_with("[[") {
                let inner = header.split(']').next().unwrap_or_default().trim();
                // `rest` keeps the `]`, which ends the key.
                let rest = header.trim_start().strip_prefix("dependencies.");
                if inner == "dependencies" {
                    in_deps = true;
                } else if let Some(rest) = rest.map(str::trim_start)
                    && let Some((key, len, false)) = toml_key(rest)
                {
                    let offset = start + (trimmed.len() - rest.len());
                    if declare(&mut seen, key, Decl::Whole) {
                        repeated.push((Span::new(offset, offset + len), key.to_string()));
                        blanking = true;
                        blank = true;
                    }
                }
            }
        } else if blanking {
            blank = true;
        } else if in_deps && let Some((key, len, dotted)) = toml_key(trimmed) {
            let decl = if dotted { Decl::Dotted } else { Decl::Whole };
            if declare(&mut seen, key, decl) {
                repeated.push((Span::new(start, start + len), key.to_string()));
                blank = true;
            }
            value.read(trimmed.get(len..).unwrap_or_default());
            blank_value = blank;
        } else if !trimmed.starts_with('#') {
            value.read(trimmed);
            blank_value = blank;
        }
        if blank {
            // One space per byte, so every later offset stands.
            out.extend(line.bytes().map(|b| if b == b'\n' { '\n' } else { ' ' }));
        } else {
            out.push_str(line);
        }
    }
    (out, repeated)
}

/// Whether a value is still open at the end of a line: inside a `"""`
/// string, or inside brackets or braces. Escaped quotes and `'''`
/// strings are not told apart, which suits manifests as TOML writers
/// produce them.
#[derive(Default)]
struct Open {
    string: bool,
    depth: usize,
}

impl Open {
    fn is_open(&self) -> bool {
        self.string || self.depth > 0
    }

    fn read(&mut self, line: &str) {
        let mut rest = line;
        while !rest.is_empty() {
            if let Some(r) = rest.strip_prefix("\"\"\"") {
                self.string = !self.string;
                rest = r;
                continue;
            }
            let mut chars = rest.chars();
            let c = chars.next().unwrap_or_default();
            if !self.string {
                match c {
                    // A one-line string: skip to its end, so a bracket in
                    // a path does not open a value.
                    '"' | '\'' => {
                        let end = chars
                            .as_str()
                            .find(c)
                            .map_or("", |i| chars.as_str().get(i + 1..).unwrap_or_default());
                        rest = end;
                        continue;
                    }
                    '#' => return,
                    '[' | '{' => self.depth += 1,
                    ']' | '}' => self.depth = self.depth.saturating_sub(1),
                    _ => {}
                }
            }
            rest = chars.as_str();
        }
    }
}

/// Records a declaration of `key`, and says whether it repeats one: a
/// whole declaration after any other, or a piece after a whole one.
fn declare(seen: &mut HashMap<String, Decl>, key: &str, decl: Decl) -> bool {
    match seen.get(key) {
        Some(&Decl::Dotted) if decl == Decl::Dotted => false,
        Some(_) => true,
        None => {
            seen.insert(key.to_string(), decl);
            false
        }
    }
}

/// The first key of a `key = …`, `key.sub = …` or `key]` text: the key
/// (unquoted), its written length, and whether a `.` follows it.
fn toml_key(line: &str) -> Option<(&str, usize, bool)> {
    let (key, len) = if let Some(rest) = line.strip_prefix('"') {
        let end = rest.find('"')?;
        (rest.get(..end)?, end + 2)
    } else {
        let end = line
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
            .unwrap_or(line.len());
        (line.get(..end)?, end)
    };
    if key.is_empty() {
        return None;
    }
    let after = line.get(len..)?.trim_start();
    match after.chars().next() {
        Some('.') => Some((key, len, true)),
        Some('=' | ']') => Some((key, len, false)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_handle_is_blanked_keeping_offsets() {
        let src = "[package]\nname = \"app\"\n[dependencies]\nb = 1\nb = 2 # é\nc = 3\n";
        let (text, rep) = blank_repeated_handles(src);
        assert_eq!(text.len(), src.len());
        assert_eq!(rep.len(), 1);
        let (span, name) = &rep[0];
        assert_eq!(name, "b");
        assert_eq!(src.get(span.range()), Some("b"));
        assert!(text.contains("c = 3"));
        assert_eq!(text.matches("b = ").count(), 1);
    }

    #[test]
    fn quoted_keys_and_tables_repeat_and_dotted_keys_do_not() {
        let src = "[dependencies]\n\"b\" = 1\nc.path = \"x\"\nc.rev = \"y\"\n\
                   [dependencies.b]\npath = \"z\"\n[grants]\nx = 1\n";
        let (text, rep) = blank_repeated_handles(src);
        let names: Vec<&str> = rep.iter().map(|(_, n)| n.as_str()).collect();
        assert_eq!(names, vec!["b"]);
        let at = rep.first().map(|(span, _)| span.start as usize);
        assert_eq!(at, src.find("b]"), "the span is the table's key");
        assert_eq!(text.len(), src.len());
        assert!(!text.contains("path = \"z\""));
        assert!(text.contains("x = 1"));
        assert!(text.contains("c.rev"));
    }

    #[test]
    fn multi_line_values_are_not_keys_and_repeat_whole() {
        let src = "[dependencies]\nd = { path = \"x[y\" }\na = [\n 1,\n]\na = [\n 2,\n]\n\
                   b = \"\"\"\nc = 1\n\"\"\"\nc = 2\nd = 3\n";
        let (text, rep) = blank_repeated_handles(src);
        let names: Vec<&str> = rep.iter().map(|(_, n)| n.as_str()).collect();
        assert_eq!(names, vec!["a", "d"]);
        assert!(
            !text.contains("2,"),
            "the repeat's continuation lines are blanked"
        );
        assert!(text.contains("c = 2"));
    }

    #[test]
    fn keys_outside_dependencies_may_repeat_names() {
        let src = "[dependencies]\nb = 1\n[grants]\nb = 2\n";
        assert!(blank_repeated_handles(src).1.is_empty());
    }
}
