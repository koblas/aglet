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
    /// foreign items (spec section 8). `None` when `[grants]` or `foreign`
    /// has the wrong shape, which is its own E0999 (decision SI-16).
    pub(crate) foreign: Option<Vec<String>>,
    /// `[bootstrap.limits]`: the interpreter's limits for this package,
    /// a toolchain setting the spec does not name (decision TL-9).
    pub(crate) limits: LimitSettings,
}

/// The limits a package's `[bootstrap.limits]` table sets; each one left
/// out keeps its default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct LimitSettings {
    calls: Option<usize>,
    heap: Option<usize>,
    stack: Option<usize>,
    steps: Option<u64>,
}

impl LimitSettings {
    /// `base` with these settings in place. The stack share never grows
    /// past `base`'s: the interpreter's thread is no larger.
    pub(crate) fn apply(&self, base: agl_interp::Limits) -> agl_interp::Limits {
        agl_interp::Limits {
            calls: self.calls.unwrap_or(base.calls),
            heap: self.heap.unwrap_or(base.heap),
            stack: self.stack.map_or(base.stack, |s| s.min(base.stack)),
            test_steps: self.steps.unwrap_or(base.test_steps),
            steps: match base.steps {
                Some(_) => self.steps.or(base.steps),
                None => None,
            },
        }
    }
}

/// Reads `[bootstrap.limits]`: `calls`, `heap_mib`, `stack_mib` and
/// `steps`, each a positive integer.
fn read_limits(bootstrap: Option<&toml::Value>) -> Result<LimitSettings, String> {
    let Some(limits) = bootstrap.and_then(|b| b.get("limits")) else {
        return Ok(LimitSettings::default());
    };
    let Some(table) = limits.as_table() else {
        return Err("`[bootstrap.limits]` must be a table".into());
    };
    let mut out = LimitSettings::default();
    for (key, value) in table {
        let n = value
            .as_integer()
            .filter(|&n| n > 0)
            .and_then(|n| u64::try_from(n).ok())
            .ok_or_else(|| format!("`[bootstrap.limits] {key}` must be a positive integer"))?;
        let size = |n: u64| usize::try_from(n).ok();
        let mib = |n: u64| n.checked_mul(1 << 20).and_then(size);
        let set = match key.as_str() {
            "calls" => size(n).map(|v| out.calls = Some(v)),
            "heap_mib" => mib(n).map(|v| out.heap = Some(v)),
            "stack_mib" => mib(n).map(|v| out.stack = Some(v)),
            "steps" => {
                out.steps = Some(n);
                Some(())
            }
            _ => {
                return Err(format!(
                    "`[bootstrap.limits]` has no setting `{key}`: it takes `calls`, `heap_mib`, `stack_mib` and `steps`"
                ));
            }
        };
        if set.is_none() {
            return Err(format!("`[bootstrap.limits] {key}` is too large"));
        }
    }
    Ok(out)
}

#[derive(Deserialize)]
struct Raw {
    package: Option<RawPackage>,
    #[serde(default)]
    dependencies: BTreeMap<Spanned<String>, toml::Value>,
    bootstrap: Option<toml::Value>,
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
    let invalid = |e: toml::de::Error| {
        let span = e
            .span()
            .map_or(whole, |r| Span::new(r.start, r.end.max(r.start)));
        let d = Diagnostic::error(
            "E0999",
            span,
            format!("agl.toml is not valid: {}", e.message()),
        );
        (None, vec![d])
    };
    // Parsed once: `[grants]` is read from the spanned table, the rest
    // through serde.
    let doc = match toml::de::DeTable::parse(&text) {
        Ok(doc) => doc,
        Err(e) => return invalid(e),
    };
    let grants = read_grants(doc.get_ref());
    let raw = match Raw::deserialize(toml::de::Deserializer::from(doc)) {
        Ok(raw) => raw,
        Err(e) => return invalid(e),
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
    let limits = match read_limits(raw.bootstrap.as_ref()) {
        Ok(l) => l,
        Err(e) => return bad(e),
    };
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
    let foreign = match grants {
        Ok(f) => Some(f),
        Err(d) => {
            diags.push(d);
            None
        }
    };
    (
        Some(Manifest {
            name,
            dependencies,
            foreign,
            limits,
        }),
        diags,
    )
}

/// Reads `[grants] foreign` from the parsed manifest: the names it lists,
/// none when there is no `[grants]` or no `foreign`, or the E0999 at a
/// value of the wrong shape (decision SI-16). Other keys of `[grants]` are
/// not read.
fn read_grants(doc: &toml::de::DeTable<'_>) -> Result<Vec<String>, Diagnostic> {
    use toml::de::{DeTable, DeValue};
    fn field<'t, 'i>(t: &'t DeTable<'i>, key: &str) -> Option<&'t Spanned<DeValue<'i>>> {
        t.iter().find(|(k, _)| k.get_ref() == key).map(|(_, v)| v)
    }
    let at = |v: &Spanned<DeValue<'_>>, msg: &str| {
        let r = v.span();
        Diagnostic::error("E0999", Span::new(r.start, r.end.max(r.start)), msg)
    };
    let Some(grants) = field(doc, "grants") else {
        return Ok(Vec::new());
    };
    let DeValue::Table(grants_table) = grants.get_ref() else {
        return Err(at(
            grants,
            "`grants` must be a table: `[grants]` then `foreign = [\"<package>\"]`",
        ));
    };
    let Some(foreign) = field(grants_table, "foreign") else {
        return Ok(Vec::new());
    };
    let list_msg = "`[grants] foreign` must be a list of package names, as `foreign = [\"app\"]`";
    let DeValue::Array(items) = foreign.get_ref() else {
        return Err(at(foreign, list_msg));
    };
    items
        .iter()
        .map(|v| match v.get_ref() {
            DeValue::String(s) => Ok(s.to_string()),
            _ => Err(at(v, list_msg)),
        })
        .collect()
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

    fn limits_of(text: &str) -> Result<LimitSettings, String> {
        let v: toml::Value = toml::from_str(text).map_err(|e| e.to_string())?;
        read_limits(v.get("bootstrap"))
    }

    #[test]
    fn bootstrap_limits_override_only_what_they_name() {
        let l = limits_of("[bootstrap.limits]\ncalls = 10\nheap_mib = 2\nstack_mib = 4096\n");
        let l = l.expect("valid");
        let test = l.apply(agl_interp::Limits::DEFAULT);
        assert_eq!(test.calls, 10);
        assert_eq!(test.heap, 2 << 20);
        // The stack share never grows past the default.
        assert_eq!(test.stack, agl_interp::Limits::DEFAULT.stack);
        assert_eq!(test.steps, None, "tests have no compile-time step budget");
        let compile = l.apply(agl_interp::Limits::COMPILE_TIME);
        assert_eq!(compile.steps, agl_interp::Limits::COMPILE_TIME.steps);
        let steps = limits_of("[bootstrap.limits]\nsteps = 5\n").expect("valid");
        assert_eq!(steps.apply(agl_interp::Limits::COMPILE_TIME).steps, Some(5));
        assert_eq!(steps.apply(agl_interp::Limits::DEFAULT).test_steps, 5);
        assert_eq!(
            limits_of("[bootstrap.limits]\ncalls = 10\n")
                .expect("valid")
                .apply(agl_interp::Limits::DEFAULT)
                .test_steps,
            agl_interp::Limits::DEFAULT.test_steps,
            "a test keeps the default budget unless `steps` is set"
        );
        assert_eq!(limits_of("").expect("none"), LimitSettings::default());
    }

    #[test]
    fn bad_bootstrap_limits_are_refused() {
        for bad in [
            "[bootstrap]\nlimits = 3\n",
            "[bootstrap.limits]\ncalls = 0\n",
            "[bootstrap.limits]\nheap_mib = \"big\"\n",
            "[bootstrap.limits]\nfuel = 1\n",
            "[bootstrap.limits]\nheap_mib = 9223372036854775807\n",
        ] {
            assert!(limits_of(bad).is_err(), "{bad}");
        }
    }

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

    /// Decision SI-16: `[grants] foreign` is a list of strings, else one
    /// E0999 at the offending value; other keys are not read.
    #[test]
    fn grants_are_read_strictly() {
        let grants = |text: &str| {
            let doc = toml::de::DeTable::parse(text).expect(text);
            read_grants(doc.get_ref())
        };
        let ok = |text: &str| grants(text).expect(text);
        assert!(ok("[package]\nname = \"app\"\n").is_empty());
        assert!(ok("[grants]\nother = 3\n").is_empty());
        assert_eq!(ok("[grants]\nforeign = [\"a\", \"b\"]\n"), vec!["a", "b"]);
        for (text, at) in [
            ("grants = 3\n", "3"),
            ("[grants]\nforeign = \"app\"\n", "\"app\""),
            ("[grants]\nforeign = [\"a\", 2, 3]\n", "2"),
        ] {
            let d = grants(text).expect_err(text);
            assert_eq!(d.code, "E0999");
            assert_eq!(text.get(d.span.range()), Some(at), "{text}");
        }
    }

    #[test]
    fn keys_outside_dependencies_may_repeat_names() {
        let src = "[dependencies]\nb = 1\n[grants]\nb = 2\n";
        assert!(blank_repeated_handles(src).1.is_empty());
    }
}
