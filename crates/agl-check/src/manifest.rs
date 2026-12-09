//! The package manifest, `agl.toml` (spec sections 3 and 8): the package
//! name, the dependency handles, the foreign grants and build table, and
//! the toolchain's limits.

use crate::ForeignBuild;
use crate::labels::LabelRule;
use agl_syntax::{Diagnostic, Keyword, SourceFile, Span};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::num::IntErrorKind;
use toml::Spanned;
use toml::de::{DeTable, DeValue};

#[derive(Debug)]
pub(crate) struct Manifest {
    pub(crate) name: String,
    pub(crate) dependencies: Vec<Dependency>,
    /// Whether every `[dependencies]` entry names a package: false when
    /// the table, a handle (E0157) or a value (E0940) is wrong. Such an
    /// entry is the root cause of what the build then lacks, so no E0921
    /// and no dependency's E0900 is reported (design 62, 2b).
    pub(crate) dependencies_whole: bool,
    /// The handles `[grants] foreign` lists: packages that may declare
    /// foreign items (spec section 8). `None` when `[grants]` or `foreign`
    /// has the wrong shape, which is its own E0940 (decision SI-16).
    pub(crate) foreign: Option<Vec<String>>,
    /// The `[foreign]` build table; empty when it is absent or malformed,
    /// which is its own E0940 (decision SI-19).
    pub(crate) foreign_build: ForeignBuild,
    /// `[bootstrap.limits]`: the interpreter's limits for this package,
    /// a toolchain setting the spec does not name (decision TL-9).
    pub(crate) limits: LimitSettings,
    /// `[bootstrap.experiment] labels` (design 672): `None` without the
    /// key, and always in a build without the `experiment` feature.
    pub(crate) labels: Option<LabelRule>,
}

/// One `[dependencies]` entry whose handle is valid (decisions PK-5, MF-3).
#[derive(Clone, Debug)]
pub(crate) struct Dependency {
    pub(crate) handle: String,
    /// The handle's key: where a diagnostic about the package it names
    /// sits (decision LK-27).
    pub(crate) span: Span,
    /// Where the package is; `None` when the entry's shape or a value is
    /// wrong (its own E0940), so the package does not load.
    pub(crate) source: Option<DependencySource>,
}

/// Where a dependency is, as its entry writes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DependencySource {
    /// A relative directory (decision LK-9).
    Path(String),
    /// A repository and an exact revision, 7 to 40 lowercase hex digits
    /// (decision LK-8).
    Git { url: String, rev: String },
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

/// Reads `[bootstrap]`, which holds only `limits`: `calls`, `heap_mib`,
/// `stack_mib` and `steps`, each a positive integer (decisions TL-9,
/// MF-1). `None` when any of it is wrong, each wrong key its own E0940:
/// limits set wrong would change how every test runs, so the manifest is
/// then unreadable.
fn read_bootstrap(doc: &DeTable<'_>, diags: &mut Vec<Diagnostic>) -> Option<LimitSettings> {
    let mut out = LimitSettings::default();
    let Some(bootstrap) = field(doc, "bootstrap") else {
        return Some(out);
    };
    let before = diags.len();
    let shape = "`bootstrap` must be a table: `[bootstrap.limits]` then a setting such as \
                 `steps = 1000000`";
    let table = as_table(bootstrap, shape, diags)?;
    for (key, value) in table {
        if key.get_ref() == "experiment" && cfg!(feature = "experiment") {
            continue;
        }
        if key.get_ref() != "limits" {
            diags.push(no_key(key, "bootstrap", "only `limits`"));
            continue;
        }
        let shape = "`[bootstrap.limits]` must be a table of settings, such as `steps = 1000000`";
        let Some(limits) = as_table(value, shape, diags) else {
            continue;
        };
        for (key, value) in limits {
            let name = key.get_ref().as_ref();
            let parsed = match value.get_ref() {
                DeValue::Integer(i) => Some(u64::from_str_radix(i.as_str(), i.radix())),
                _ => None,
            };
            let past_u64 =
                matches!(&parsed, Some(Err(e)) if *e.kind() == IntErrorKind::PosOverflow);
            let n = parsed.and_then(Result::ok).filter(|&n| n > 0);
            let size = |n: u64| usize::try_from(n).ok();
            let mib = |n: u64| n.checked_mul(1 << 20).and_then(size);
            let set = match (name, n) {
                ("calls" | "heap_mib" | "stack_mib" | "steps", None) => {
                    let why = if past_u64 {
                        "is too large"
                    } else {
                        "must be a positive integer"
                    };
                    diags.push(at(value, format!("`[bootstrap.limits] {name}` {why}")));
                    continue;
                }
                ("calls", Some(n)) => size(n).map(|v| out.calls = Some(v)),
                ("heap_mib", Some(n)) => mib(n).map(|v| out.heap = Some(v)),
                ("stack_mib", Some(n)) => mib(n).map(|v| out.stack = Some(v)),
                ("steps", Some(n)) => {
                    out.steps = Some(n);
                    Some(())
                }
                _ => {
                    diags.push(no_key(
                        key,
                        "bootstrap.limits",
                        "`calls`, `heap_mib`, `stack_mib` and `steps`",
                    ));
                    continue;
                }
            };
            if set.is_none() {
                diags.push(at(
                    value,
                    format!("`[bootstrap.limits] {name}` is too large"),
                ));
            }
        }
    }
    (diags.len() == before).then_some(out)
}

/// Reads `[bootstrap.experiment]`, which holds only `labels`, one of
/// `"today"`, `"always"` and `"first"` (design 672). Read only in a build
/// with the `experiment` feature; in any other the table is an unknown key
/// of `[bootstrap]`. `Err` when any of it is wrong, each wrong key its own
/// E0940: a rule read wrong would change every call's diagnostics.
fn read_experiment(
    doc: &DeTable<'_>,
    diags: &mut Vec<Diagnostic>,
) -> Result<Option<LabelRule>, ()> {
    if !cfg!(feature = "experiment") {
        return Ok(None);
    }
    let Some(DeValue::Table(bootstrap)) = field(doc, "bootstrap").map(Spanned::get_ref) else {
        return Ok(None);
    };
    let Some((key, experiment)) = entry(bootstrap, "experiment") else {
        return Ok(None);
    };
    let before = diags.len();
    let shape = "`[bootstrap.experiment]` must be a table, such as `labels = \"always\"`";
    let table = as_table(experiment, shape, diags).ok_or(())?;
    let mut rule = None;
    for (key, value) in table {
        if key.get_ref() != "labels" {
            diags.push(no_key(key, "bootstrap.experiment", "only `labels`"));
            continue;
        }
        let named = match value.get_ref() {
            DeValue::String(s) => LabelRule::named(s),
            _ => None,
        };
        match named {
            Some(r) => rule = Some(r),
            None => diags.push(at(
                value,
                "`[bootstrap.experiment] labels` must be \"today\", \"always\" or \"first\"",
            )),
        }
    }
    // A table without `labels` names no rule; one whose keys are already
    // wrong has that as its one root cause.
    if rule.is_none() && diags.len() == before {
        diags.push(at(
            key,
            "`[bootstrap.experiment]` names no rule: it takes `labels`, one of \"today\", \"always\" and \"first\"",
        ));
    }
    if diags.len() == before {
        Ok(rule)
    } else {
        Err(())
    }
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

/// The top-level tables of `agl.toml`: the spec's (section 3), then the
/// toolchain's own `[bootstrap]` (decision MF-1).
const KNOWN_TABLES: [&str; 6] = [
    "package",
    "dependencies",
    "grants",
    "protect",
    "foreign",
    "bootstrap",
];

/// Reads the manifest from its spanned TOML (ruling #439, decisions N-3 and
/// MF-1 to MF-3). Each wrong key or value is its own E0940 at that key or
/// value, and each bad handle an E0157; what is wrong is dropped and the
/// rest stands. The manifest is `None`, so the names pass does not run,
/// when it is not TOML, has no valid `[package] name`, or has a wrong
/// `[bootstrap]`.
pub(crate) fn read(file: &SourceFile) -> (Option<Manifest>, Vec<Diagnostic>) {
    // A repeated key is not TOML, so it is found and blanked first: the
    // first declaration of the handle stands (decision PK-5).
    let (text, repeated) = blank_repeated_handles(file.text());
    let doc = match DeTable::parse(&text) {
        Ok(doc) => doc,
        Err(e) => return (None, vec![invalid(e)]),
    };
    let doc = doc.get_ref();
    let mut diags = unknown_tables(doc);
    let Some((package_key, package)) = entry(doc, "package") else {
        // An unknown table or key, such as `[pkg]`, is then the one root
        // cause: no second E0940 for the missing name (decision MF-2).
        if diags.is_empty() {
            diags.push(name_missing(Span::new(0, 0)));
        }
        return (None, diags);
    };
    let name = read_package(package_key, package, &mut diags);
    let limits = read_bootstrap(doc, &mut diags);
    let labels = read_experiment(doc, &mut diags);
    let (dependencies, dependencies_whole) =
        read_dependencies(doc, name.as_deref(), repeated, &mut diags);
    let foreign = read_grants(doc).map_err(|d| diags.extend(d)).ok();
    let foreign_build = read_foreign_build(doc).unwrap_or_else(|d| {
        diags.extend(d);
        ForeignBuild::default()
    });
    read_protect(doc, &mut diags);
    let (Some(name), Some(limits), Ok(labels)) = (name, limits, labels) else {
        return (None, diags);
    };
    let manifest = Manifest {
        name,
        dependencies,
        dependencies_whole,
        foreign,
        foreign_build,
        limits,
        labels,
    };
    (Some(manifest), diags)
}

/// The E0940 for text that is not TOML.
fn invalid(e: toml::de::Error) -> Diagnostic {
    let span = e
        .span()
        .map_or(Span::new(0, 0), |r| Span::new(r.start, r.end.max(r.start)));
    Diagnostic::error(
        "package-manifest-invalid",
        span,
        format!("agl.toml is not valid: {}", e.message()),
    )
}

/// One E0940 per top-level key that is not a known table, at the key,
/// naming the closest known table (ruling #439).
fn unknown_tables(doc: &DeTable<'_>) -> Vec<Diagnostic> {
    let mut diags = Vec::new();
    for (key, value) in doc {
        let name = key.get_ref().as_ref();
        if KNOWN_TABLES.contains(&name) {
            continue;
        }
        let shown = name.escape_debug();
        let msg = match (value.get_ref(), table_of_key(name)) {
            (DeValue::Table(_), _) => format!(
                "agl.toml has no table `{shown}`: did you mean `[{}]`?",
                closest_table(name)
            ),
            (_, Some(table)) => {
                format!("agl.toml has no top-level key `{shown}`: it belongs under `[{table}]`")
            }
            (_, None) => format!(
                "agl.toml has no top-level key `{shown}`: did you mean `[{}]`?",
                closest_table(name)
            ),
        };
        diags.push(at(key, msg));
    }
    diags
}

/// The known table that takes `key`, for a key written above every table
/// header (decision MF-2).
fn table_of_key(key: &str) -> Option<&'static str> {
    match key {
        "name" | "version" | "edition" => Some("package"),
        "sources" | "link" => Some("foreign"),
        "paths" => Some("protect"),
        "limits" => Some("bootstrap"),
        _ => None,
    }
}

/// The known table closest to `name` (decision MF-2): the shortest one
/// that holds `name`'s characters in order (`deps` in `dependencies`),
/// else the one fewest edits away; a tie goes to the first in
/// [`KNOWN_TABLES`].
fn closest_table(name: &str) -> &'static str {
    let holds = |t: &str| {
        let mut rest = t.chars();
        name.chars().all(|c| rest.any(|r| r == c))
    };
    let pick = |score: &dyn Fn(&str) -> Option<usize>| {
        KNOWN_TABLES
            .iter()
            .filter_map(|&t| score(t).map(|s| (s, t)))
            .min_by_key(|&(s, _)| s)
            .map(|(_, t)| t)
    };
    pick(&|t| holds(t).then_some(t.len()))
        .or_else(|| pick(&|t| Some(crate::closest::levenshtein(name, t))))
        .unwrap_or("package")
}

/// Reads `[package]`: `name`, a module name other than `std`, and
/// `version` and `edition`, strings (decision MF-3). The name, or `None`
/// with its E0940: at the `[package]` key when there is no `name`, else at
/// the value.
fn read_package(
    key: &Spanned<Cow<'_, str>>,
    package: &Spanned<DeValue<'_>>,
    diags: &mut Vec<Diagnostic>,
) -> Option<String> {
    let shape = "`package` must be a table: `[package]` then `name = \"app\"`";
    let table = as_table(package, shape, diags)?;
    for (k, v) in table {
        match k.get_ref().as_ref() {
            "name" => {}
            what @ ("version" | "edition") => {
                if !matches!(v.get_ref(), DeValue::String(_)) {
                    let example = if what == "version" { "0.1.0" } else { "2027" };
                    diags.push(at(
                        v,
                        format!("`[package] {what}` must be a string, as `{what} = \"{example}\"`"),
                    ));
                }
            }
            _ => diags.push(no_key(k, "package", "`name`, `version` and `edition`")),
        }
    }
    let Some(name) = field(table, "name") else {
        let r = key.span();
        diags.push(name_missing(Span::new(r.start, r.end.max(r.start))));
        return None;
    };
    let DeValue::String(s) = name.get_ref() else {
        diags.push(at(name, "`[package] name` must be a string"));
        return None;
    };
    let why = if s == "std" {
        "package name `std` is taken by the standard library: choose another name".to_string()
    } else if !is_module_name(s) {
        format!(
            "package name `{}` is not a module name: it must match `[a-z_][a-z0-9_]*` and not \
             be a reserved word",
            s.escape_debug()
        )
    } else {
        return Some(s.to_string());
    };
    diags.push(at(name, why));
    None
}

/// Reads `[dependencies]`: the valid handles (decisions PK-5, MF-3). A bad
/// handle is E0157 at it and is dropped. A value of the wrong shape is
/// E0940 at it, and its handle is kept: the handle is still declared, so
/// its imports give no second diagnostic. `name` is the package's, when it
/// is valid. The flag says whether every entry names a package.
fn read_dependencies(
    doc: &DeTable<'_>,
    name: Option<&str>,
    repeated: Vec<(Span, String)>,
    diags: &mut Vec<Diagnostic>,
) -> (Vec<Dependency>, bool) {
    diags.extend(repeated.into_iter().map(|(span, handle)| {
        Diagnostic::error(
            "package-handle-duplicate",
            span,
            format!(
                "handle `{handle}` is declared twice under `[dependencies]`; a handle is unique \
                 in its manifest"
            ),
        )
    }));
    let mut dependencies = Vec::new();
    let Some(value) = field(doc, "dependencies") else {
        return (dependencies, true);
    };
    let shape = "`dependencies` must be a table: `[dependencies]` then \
                 `billing = { path = \"../billing\" }`";
    let Some(table) = as_table(value, shape, diags) else {
        return (dependencies, false);
    };
    let mut whole = true;
    for (key, value) in table {
        let handle = key.get_ref().as_ref();
        let why = if handle == "std" {
            Some("`std` is the standard library".to_string())
        } else if Some(handle) == name {
            Some(format!("`{handle}` is this package's own name"))
        } else if !is_module_name(handle) {
            Some(
                "a handle is a lower-case name, `[a-z_][a-z0-9_]*`, not `_` and not a reserved \
                 word"
                    .to_string(),
            )
        } else {
            None
        };
        let source = dependency_shape(handle, value)
            .map_err(|d| diags.push(d))
            .ok();
        whole &= why.is_none() && source.is_some();
        match why {
            Some(why) => {
                let r = key.span();
                diags.push(Diagnostic::error(
                    "package-handle-invalid",
                    Span::new(r.start, r.end),
                    format!(
                        "`{handle}` cannot be a dependency handle: {why}; choose another handle"
                    ),
                ));
            }
            None => {
                let r = key.span();
                dependencies.push(Dependency {
                    handle: handle.to_string(),
                    span: Span::new(r.start, r.end),
                    source,
                });
            }
        }
    }
    // The table iterates by key; a build walks entries in manifest order
    // (decision LK-27).
    dependencies.sort_by_key(|d| d.span.start);
    (dependencies, whole)
}

/// Where a dependency is, when its value has one of its two shapes,
/// `{ path = … }` or `{ git = …, rev = … }`, each a string, with a
/// relative `path` and a `rev` of 7 to 40 lowercase hex digits (decisions
/// LK-8, LK-9); else the E0940 at the first thing wrong.
fn dependency_shape(
    handle: &str,
    value: &Spanned<DeValue<'_>>,
) -> Result<DependencySource, Diagnostic> {
    let h = handle.escape_debug();
    let forms = format!(
        "a dependency is `{h} = {{ path = \"../{h}\" }}` or \
         `{h} = {{ git = \"https://…\", rev = \"<revision>\" }}`"
    );
    let DeValue::Table(table) = value.get_ref() else {
        return Err(at(
            value,
            format!("dependency `{h}` has the wrong shape: {forms}"),
        ));
    };
    for (k, v) in table {
        let key = k.get_ref().as_ref();
        if !matches!(key, "path" | "git" | "rev") {
            return Err(no_key(
                k,
                &format!("dependencies.{h}"),
                "`path`, or `git` and `rev`",
            ));
        }
        if !matches!(v.get_ref(), DeValue::String(_)) {
            return Err(at(
                v,
                format!("`{key}` of dependency `{h}` must be a string: {forms}"),
            ));
        }
    }
    let path = entry(table, "path");
    let git = entry(table, "git");
    let rev = entry(table, "rev");
    let text = |v: &Spanned<DeValue<'_>>| match v.get_ref() {
        DeValue::String(s) => s.to_string(),
        _ => String::new(),
    };
    let wrong = match (path, git, rev) {
        (Some((_, p)), None, None) => {
            let value = text(p);
            if value.is_empty() {
                // Decision LK-37: an empty path names no directory.
                return Err(at(
                    p,
                    format!(
                        "`path` of dependency `{h}` is empty; write the package's directory \
                         relative to this package's, as `../{h}`"
                    ),
                ));
            }
            if is_absolute(&value) {
                return Err(at(
                    p,
                    format!(
                        "`path` of dependency `{h}` is absolute; write it relative to this \
                         package's directory, as `../{h}`, so the build does not depend on the \
                         machine"
                    ),
                ));
            }
            return Ok(DependencySource::Path(value));
        }
        (None, Some((_, g)), Some((_, r))) => {
            let rev = text(r);
            if !is_revision(&rev) {
                return Err(at(
                    r,
                    format!(
                        "`rev` of dependency `{h}` must name an exact revision: 7 to 40 \
                         lowercase hex digits of a commit, not a branch or tag"
                    ),
                ));
            }
            return Ok(DependencySource::Git { url: text(g), rev });
        }
        (Some(_), Some((k, _)), _) | (Some(_), None, Some((k, _))) => at(
            k,
            format!("a path dependency takes no `{}`: {forms}", k.get_ref()),
        ),
        (None, Some((k, _)), None) => at(k, format!("`git` needs a `rev`: {forms}")),
        (None, None, Some((k, _))) => at(k, format!("`rev` needs a `git`: {forms}")),
        (None, None, None) => at(value, format!("dependency `{h}` names no source: {forms}")),
    };
    Err(wrong)
}

/// Whether a `path` is absolute: rooted, or with a drive letter.
fn is_absolute(path: &str) -> bool {
    let mut chars = path.chars();
    path.starts_with(['/', '\\'])
        || (chars.next().is_some_and(|c| c.is_ascii_alphabetic()) && chars.next() == Some(':'))
}

/// Whether `rev` names an exact revision: 7 to 40 lowercase hex digits
/// (decision LK-8).
fn is_revision(rev: &str) -> bool {
    (7..=40).contains(&rev.len()) && rev.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Reads `[grants] foreign` (decision SI-16): the names it lists, none
/// when there is no `[grants]` or no `foreign`. `[grants]` holds only
/// `foreign`, a list of strings; else one E0940 per wrong key, and no name
/// counts as granted.
fn read_grants(doc: &DeTable<'_>) -> Result<Vec<String>, Vec<Diagnostic>> {
    let Some(grants) = field(doc, "grants") else {
        return Ok(Vec::new());
    };
    let mut errors = Vec::new();
    let shape = "`grants` must be a table: `[grants]` then `foreign = [\"<package>\"]`";
    let Some(table) = as_table(grants, shape, &mut errors) else {
        return Err(errors);
    };
    let mut names = Vec::new();
    for (key, value) in table {
        if key.get_ref() != "foreign" {
            errors.push(no_key(key, "grants", "only `foreign`"));
            continue;
        }
        let list_msg =
            "`[grants] foreign` must be a list of package names, as `foreign = [\"app\"]`";
        match strings(value, list_msg) {
            Ok(list) => names = list,
            Err(d) => errors.push(d),
        }
    }
    if errors.is_empty() {
        Ok(names)
    } else {
        Err(errors)
    }
}

/// Checks `[protect]`: only `paths`, a list of strings (spec section 3).
/// The paths are not used yet: `agl oracle-diff` will read them.
fn read_protect(doc: &DeTable<'_>, diags: &mut Vec<Diagnostic>) {
    let Some(protect) = field(doc, "protect") else {
        return;
    };
    let shape = "`protect` must be a table: `[protect]` then `paths = [\"spec/**\"]`";
    let Some(table) = as_table(protect, shape, diags) else {
        return;
    };
    for (key, value) in table {
        if key.get_ref() != "paths" {
            diags.push(no_key(key, "protect", "only `paths`"));
        } else if let Err(d) = strings(
            value,
            "`[protect] paths` must be a list of path patterns, as `paths = [\"spec/**\"]`",
        ) {
            diags.push(d);
        }
    }
}

/// A list of strings, or the E0940 at the value when it is not a list, or
/// at its first entry that is not a string.
fn strings(value: &Spanned<DeValue<'_>>, msg: &str) -> Result<Vec<String>, Diagnostic> {
    let DeValue::Array(items) = value.get_ref() else {
        return Err(at(value, msg));
    };
    items
        .iter()
        .map(|v| match v.get_ref() {
            DeValue::String(s) => Ok(s.to_string()),
            _ => Err(at(v, msg)),
        })
        .collect()
}

/// `value` as a table, or `None` with the E0940 `msg` at it.
fn as_table<'t, 'i>(
    value: &'t Spanned<DeValue<'i>>,
    msg: &str,
    diags: &mut Vec<Diagnostic>,
) -> Option<&'t DeTable<'i>> {
    match value.get_ref() {
        DeValue::Table(t) => Some(t),
        _ => {
            diags.push(at(value, msg));
            None
        }
    }
}

/// The E0940 at a key `table` does not take; `takes` lists the ones it does.
fn no_key(key: &Spanned<Cow<'_, str>>, table: &str, takes: &str) -> Diagnostic {
    at(
        key,
        format!(
            "`[{table}]` has no key `{}`: it takes {takes}",
            key.get_ref().escape_debug()
        ),
    )
}

/// The key and value under `key` in a parsed table.
fn entry<'t, 'i>(
    t: &'t DeTable<'i>,
    key: &str,
) -> Option<(&'t Spanned<Cow<'i, str>>, &'t Spanned<DeValue<'i>>)> {
    t.iter().find(|(k, _)| k.get_ref() == key)
}

/// The value under `key` in a parsed table.
fn field<'t, 'i>(t: &'t DeTable<'i>, key: &str) -> Option<&'t Spanned<DeValue<'i>>> {
    entry(t, key).map(|(_, v)| v)
}

/// The manifest names no package: `[package]` is missing, or has no `name`.
fn name_missing(span: Span) -> Diagnostic {
    Diagnostic::error(
        "package-name-missing",
        span,
        "agl.toml has no `[package] name`",
    )
}

/// An E0940 at a spanned key or value of the manifest.
fn at<T>(v: &Spanned<T>, msg: impl Into<String>) -> Diagnostic {
    let r = v.span();
    Diagnostic::error(
        "package-manifest-invalid",
        Span::new(r.start, r.end.max(r.start)),
        msg,
    )
}

/// Reads the `[foreign]` build table (spec section 8 rule 3; design 350):
/// its `sources` and `link` lists, empty when there is no table. A
/// malformed table gives one E0940 per bad key, at an unknown key, at a
/// value that is not a list, or at the first bad entry of a list
/// (decisions SI-19 to SI-21, SI-24); then no part of the table is kept.
fn read_foreign_build(doc: &DeTable<'_>) -> Result<ForeignBuild, Vec<Diagnostic>> {
    let Some(foreign) = field(doc, "foreign") else {
        return Ok(ForeignBuild::default());
    };
    let DeValue::Table(table) = foreign.get_ref() else {
        return Err(vec![at(
            foreign,
            "`foreign` must be a table: `[foreign]` then `sources = [\"c/shim.c\"]` and \
             `link = [\"zstd\"]`",
        )]);
    };
    let mut build = ForeignBuild::default();
    let mut errors = Vec::new();
    for (key, value) in table {
        let read = match key.get_ref().as_ref() {
            "sources" => read_build_list(value, &SOURCES).map(|l| build.sources = l),
            "link" => read_build_list(value, &LINK).map(|l| build.link = l),
            _ => Err(no_key(key, "foreign", "`sources` and `link`")),
        };
        if let Err(d) = read {
            errors.push(d);
        }
    }
    if errors.is_empty() {
        Ok(build)
    } else {
        Err(errors)
    }
}

/// One list of the `[foreign]` table: its key, the form each entry takes,
/// and the words that describe that form.
struct BuildList {
    key: &'static str,
    form: fn(&str) -> bool,
    what: &'static str,
    rule: &'static str,
    example: &'static str,
}

const SOURCES: BuildList = BuildList {
    key: "sources",
    form: is_source_path_form,
    what: "source path inside the package",
    rule: "plain names joined by `/`, each `[A-Za-z0-9_][A-Za-z0-9_.+-]*`, as `c/shim.c`",
    example: "c/shim.c",
};

const LINK: BuildList = BuildList {
    key: "link",
    form: is_plain_name,
    what: "library name",
    rule: "one plain name, `[A-Za-z0-9_][A-Za-z0-9_.+-]*`, as `zstd` for `-lzstd`",
    example: "zstd",
};

/// Reads one `[foreign]` list: its strings in order, or the E0940 at the
/// value when it is not a list, or at its first entry that is not a
/// string, not of the list's form, or a repeat.
fn read_build_list(
    value: &Spanned<DeValue<'_>>,
    list: &BuildList,
) -> Result<Vec<String>, Diagnostic> {
    let BuildList {
        key,
        form,
        what,
        rule,
        example,
    } = list;
    let shape =
        format!("`[foreign] {key}` must be a list of strings, as `{key} = [\"{example}\"]`");
    let DeValue::Array(items) = value.get_ref() else {
        return Err(at(value, shape));
    };
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let DeValue::String(s) = item.get_ref() else {
            return Err(at(item, shape));
        };
        let shown = s.escape_debug();
        if !form(s) {
            return Err(at(item, format!("`{shown}` is not a {what}: write {rule}")));
        }
        if !seen.insert(s.as_ref()) {
            return Err(at(
                item,
                format!("`{shown}` is listed twice in `[foreign] {key}`: list each once"),
            ));
        }
        out.push(s.to_string());
    }
    Ok(out)
}

/// Whether `s` is a plain name, `[A-Za-z0-9_][A-Za-z0-9_.+-]*`: never a
/// flag, a response file, a hidden or parent segment, or a separator.
fn is_plain_name(s: &str) -> bool {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphanumeric() || c == '_' => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '+' | '-'))
}

/// Whether `s` can be a `[foreign] sources` entry: plain names joined by
/// `/`, so a path inside the package that no C compiler reads as a flag.
fn is_source_path_form(s: &str) -> bool {
    s.split('/').all(is_plain_name)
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

    fn limits_of(text: &str) -> Result<LimitSettings, Vec<Diagnostic>> {
        let doc = DeTable::parse(text).expect(text);
        let mut diags = Vec::new();
        read_bootstrap(doc.get_ref(), &mut diags).ok_or(diags)
    }

    /// The whole manifest read: whether it stands, and the text under each
    /// diagnostic's span, with its code, sorted.
    fn read_spans(text: &str) -> (bool, Vec<(&'static str, String)>) {
        let (m, d) = read(&SourceFile::new("agl.toml", text));
        let mut at: Vec<_> = d
            .iter()
            .map(|d| (d.code, text.get(d.span.range()).unwrap_or("?").to_string()))
            .collect();
        at.sort();
        (m.is_some(), at)
    }

    /// Each E0940 at the text it names, and whether the manifest stands.
    fn e0940_at(text: &str, stands: bool, want: &[&str]) {
        let (m, at) = read_spans(text);
        let mut want: Vec<_> = want
            .iter()
            .map(|w| ("package-manifest-invalid", w.to_string()))
            .collect();
        want.sort();
        assert_eq!(at, want, "{text}");
        assert_eq!(m, stands, "{text}");
    }

    /// Ruling #439: an E0940 sits at the value or key at fault; only a
    /// manifest with no `[package]` at all has nothing to point at.
    #[test]
    fn package_errors_sit_at_the_value() {
        e0940_at("[package]\nname = 3\n", false, &["3"]);
        e0940_at("[package]\nname = \"std\"\n", false, &["\"std\""]);
        e0940_at("[package]\nname = \"My-App\"\n", false, &["\"My-App\""]);
        assert_eq!(
            read_spans("[package]\nversion = \"1\"\n"),
            (false, vec![("package-name-missing", "package".to_string())])
        );
        e0940_at("package = 3\n", false, &["3"]);
        assert_eq!(
            read_spans("[dependencies]\n"),
            (false, vec![("package-name-missing", String::new())])
        );
        e0940_at(
            "[package]\nname = \"app\"\nversion = 3\nedition = 2027\nlicense = \"MIT\"\n",
            true,
            &["3", "2027", "license"],
        );
    }

    /// Decision MF-3: a dependency is `{ path }` or `{ git, rev }`, whole
    /// or dotted; a bad one is one E0940 and the rest stands.
    #[test]
    fn dependency_shapes_are_read_strictly() {
        let head = "[package]\nname = \"app\"\n[dependencies]\n";
        let deps = |body: &str| {
            let text = format!("{head}{body}");
            let (m, d) = read(&SourceFile::new("agl.toml", &text));
            let handles = m
                .map(|m| m.dependencies.into_iter().map(|d| d.handle).collect())
                .unwrap_or_default();
            (handles, d.len())
        };
        assert_eq!(
            deps(
                "a = { path = \"../a\" }\nb = { git = \"u\", rev = \"4f2a9c1\" }\nc.path = \"../c\"\n"
            ),
            (vec!["a".into(), "b".into(), "c".into()], 0)
        );
        assert_eq!(
            deps("[dependencies.d]\npath = \"../d\"\n"),
            (vec!["d".into()], 0)
        );
        for (body, at) in [
            ("a = 3\n", "3"),
            ("a = \"../a\"\n", "\"../a\""),
            ("a = { path = 3 }\n", "3"),
            ("a = { path = \"p\", rev = \"r\" }\n", "rev"),
            ("a = { path = \"/opt/a\" }\n", "\"/opt/a\""),
            ("a = { path = \"C:\\\\a\" }\n", "\"C:\\\\a\""),
            ("a = { git = \"g\", rev = \"main\" }\n", "\"main\""),
            ("a = { git = \"g\", rev = \"4F2A9C1\" }\n", "\"4F2A9C1\""),
            ("a = { git = \"g\", rev = \"4f2a9c\" }\n", "\"4f2a9c\""),
            ("a.path = \"p\"\na.git = \"g\"\n", "git"),
            ("a = { git = \"g\" }\n", "git"),
            ("a = { rev = \"r\" }\n", "rev"),
            ("a = { version = \"1\" }\n", "version"),
            ("a = {}\n", "{}"),
        ] {
            let text = format!("{head}{body}b = {{ path = \"../b\" }}\n");
            e0940_at(&text, true, &[at]);
            // The handle stays declared: its imports resolve, no cascade.
            assert_eq!(deps(body), (vec!["a".to_string()], 1), "{body}");
        }
        e0940_at(
            "dependencies = 3\n[package]\nname = \"app\"\n",
            true,
            &["3"],
        );
        // A bad handle with a bad value: E0157 and E0940, each its own cause.
        let text = format!("{head}std = 3\n");
        assert_eq!(
            read_spans(&text).1,
            [
                ("package-handle-invalid", "std".to_string()),
                ("package-manifest-invalid", "3".to_string())
            ]
        );
    }

    /// Decision MF-3: `[protect]` holds only `paths`, a list of strings;
    /// `[grants]` only `foreign`; `[bootstrap]` only `limits`.
    #[test]
    fn other_tables_take_only_their_keys() {
        let head = "[package]\nname = \"app\"\n";
        let cases: [(&str, bool, &[&str]); 9] = [
            ("[protect]\npaths = [\"spec/**\"]\n", true, &[]),
            ("[protect]\npaths = \"spec/**\"\n", true, &["\"spec/**\""]),
            ("[protect]\npaths = [\"a\", 3]\n", true, &["3"]),
            ("[protect]\npath = []\n", true, &["path"]),
            ("protect = 3\n", true, &["3"]),
            ("[grants]\nforeign = []\nother = 3\n", true, &["other"]),
            ("bootstrap = 3\n", false, &["3"]),
            ("[bootstrap]\nlimit = 3\n", false, &["limit"]),
            ("[bootstrap.limts]\nsteps = 5\n", false, &["limts"]),
        ];
        for (body, stands, want) in cases {
            // The body first, so that a bare key is top-level.
            e0940_at(&format!("{body}{head}"), stands, want);
        }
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
        for (bad, at) in [
            ("[bootstrap]\nlimits = 3\n", "3"),
            ("[bootstrap.limits]\ncalls = 0\n", "0"),
            ("[bootstrap.limits]\ncalls = -2\n", "-2"),
            ("[bootstrap.limits]\nheap_mib = \"big\"\n", "\"big\""),
            ("[bootstrap.limits]\nfuel = 1\n", "fuel"),
            (
                "[bootstrap.limits]\nheap_mib = 9223372036854775807\n",
                "9223372036854775807",
            ),
        ] {
            let d = limits_of(bad).expect_err(bad);
            let spans: Vec<_> = d.iter().map(|d| bad.get(d.span.range())).collect();
            assert_eq!(spans, [Some(at)], "{bad}");
        }
        for (src, want) in [
            (
                "[bootstrap.limits]\nheap_mib = 99999999999999999999\n",
                "`[bootstrap.limits] heap_mib` is too large",
            ),
            (
                "[bootstrap.limits]\ncalls = -99999999999999999999\n",
                "`[bootstrap.limits] calls` must be a positive integer",
            ),
        ] {
            let d = limits_of(src).expect_err(src);
            let msgs: Vec<_> = d.iter().map(|d| d.message.as_str()).collect();
            assert_eq!(msgs, [want], "{src}");
        }
        let two = "[bootstrap.limits]\nstepz = 5\nheap_mib = 0\n";
        assert_eq!(limits_of(two).expect_err(two).len(), 2);
        let hex = "[bootstrap.limits]\nsteps = 0x10\n";
        assert_eq!(limits_of(hex).expect(hex).steps, Some(16));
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

    /// Decision SI-16: `[grants]` holds only `foreign`, a list of strings,
    /// else one E0940 per wrong key, at it or at its value.
    #[test]
    fn grants_are_read_strictly() {
        let grants = |text: &str| {
            let doc = toml::de::DeTable::parse(text).expect(text);
            read_grants(doc.get_ref())
        };
        let ok = |text: &str| grants(text).expect(text);
        assert!(ok("[package]\nname = \"app\"\n").is_empty());
        assert_eq!(ok("[grants]\nforeign = [\"a\", \"b\"]\n"), vec!["a", "b"]);
        for (text, at) in [
            ("grants = 3\n", "3"),
            ("[grants]\nother = 3\n", "other"),
            ("[grants]\nforeign = \"app\"\n", "\"app\""),
            ("[grants]\nforeign = [\"a\", 2, 3]\n", "2"),
        ] {
            let d = grants(text).expect_err(text);
            let spans: Vec<_> = d.iter().map(|d| text.get(d.span.range())).collect();
            assert_eq!(spans, [Some(at)], "{text}");
        }
    }

    fn foreign_build_of(text: &str) -> Result<ForeignBuild, Vec<Diagnostic>> {
        let doc = DeTable::parse(text).expect(text);
        read_foreign_build(doc.get_ref())
    }

    /// Decisions SI-21 and SI-24: the accepted forms, and the empty ones.
    #[test]
    fn foreign_build_accepts_plain_names() {
        let ok = |text: &str| foreign_build_of(text).expect(text);
        assert_eq!(ok("[package]\nname = \"app\"\n"), ForeignBuild::default());
        assert_eq!(ok("[foreign]\n"), ForeignBuild::default());
        assert_eq!(
            ok("[foreign]\nsources = []\nlink = []\n"),
            ForeignBuild::default()
        );
        assert_eq!(
            ok(
                "[foreign]\nsources = [\"c/shim.c\", \"_x/a-b+c.cc\", \"9.c\"]\n\
                link = [\"zstd\", \"stdc++\", \"z\"]\n"
            ),
            ForeignBuild {
                sources: vec!["c/shim.c".into(), "_x/a-b+c.cc".into(), "9.c".into()],
                link: vec!["zstd".into(), "stdc++".into(), "z".into()],
            }
        );
        assert_eq!(
            ok("foreign = { link = [\"z\"] }\n").link,
            vec!["z".to_string()]
        );
    }

    /// Decisions SI-19 to SI-21 and SI-24: one E0940 per bad key, at the
    /// key, the value or the first bad entry.
    #[test]
    fn foreign_build_is_read_strictly() {
        for (text, at) in [
            ("foreign = 3\n", "3"),
            ("[[foreign]]\nsources = []\n", "[[foreign]]"),
            ("[foreign]\nsource = []\n", "source"),
            ("[foreign]\nsources = \"c/x.c\"\n", "\"c/x.c\""),
            ("[foreign]\nlink = [\"z\", 3]\n", "3"),
            ("[foreign]\nsources = [\"/abs.c\"]\n", "\"/abs.c\""),
            ("[foreign]\nsources = [\"c\\\\x.c\"]\n", "\"c\\\\x.c\""),
            ("[foreign]\nsources = [\"c//x.c\"]\n", "\"c//x.c\""),
            ("[foreign]\nsources = [\"./x.c\"]\n", "\"./x.c\""),
            ("[foreign]\nsources = [\"../x.c\"]\n", "\"../x.c\""),
            ("[foreign]\nsources = [\"c/-x.c\"]\n", "\"c/-x.c\""),
            ("[foreign]\nsources = [\"c/\"]\n", "\"c/\""),
            ("[foreign]\nsources = [\"@opts\"]\n", "\"@opts\""),
            ("[foreign]\nsources = [\"a b.c\"]\n", "\"a b.c\""),
            (
                "[foreign]\nsources = [\"c/\\u0000.c\"]\n",
                "\"c/\\u0000.c\"",
            ),
            ("[foreign]\nsources = [\"c/é.c\"]\n", "\"c/é.c\""),
            ("[foreign]\nlink = [\"-lzstd\"]\n", "\"-lzstd\""),
            (
                "[foreign]\nlink = [\"/usr/lib/libz.a\"]\n",
                "\"/usr/lib/libz.a\"",
            ),
            ("[foreign]\nlink = [\"\"]\n", "\"\""),
            ("[foreign]\nlink = [\"z\", \"-z\", \"@x\"]\n", "\"-z\""),
            ("[foreign]\nlink = [\"z\", \"y\", \"z\", \"y\"]\n", "\"z\""),
        ] {
            let d = foreign_build_of(text).expect_err(text);
            assert_eq!(d.len(), 1, "{text}: {d:?}");
            let d = d.first().expect(text);
            assert_eq!(d.code, "package-manifest-invalid");
            assert_eq!(text.get(d.span.range()), Some(at), "{text}");
        }
        let repeat = "[foreign]\nlink = [\"z\", \"y\", \"z\"]\n";
        let d = foreign_build_of(repeat).expect_err(repeat);
        let span = d.first().expect(repeat).span;
        assert_eq!(span.start, repeat.rfind("\"z\"").expect(repeat) as u32);
        let two = "[foreign]\nsources = 3\nlink = [\"-l\"]\nother = 1\n";
        let mut at: Vec<_> = foreign_build_of(two)
            .expect_err(two)
            .iter()
            .map(|d| two.get(d.span.range()).unwrap_or_default().to_string())
            .collect();
        at.sort();
        assert_eq!(at, ["\"-l\"", "3", "other"]);
    }

    /// A malformed `[foreign]` costs only itself: `[grants]` still stands.
    #[test]
    fn grants_stand_beside_a_malformed_foreign_table() {
        let text = "[package]\nname = \"app\"\n[grants]\nforeign = [\"app\"]\n\
                    [foreign]\nsources = [\"c/a.c\"]\nlink = [\"-lz\"]\n";
        let (m, d) = read(&SourceFile::new("agl.toml", text));
        let m = m.expect(text);
        assert_eq!(m.foreign, Some(vec!["app".to_string()]));
        assert_eq!(m.foreign_build, ForeignBuild::default());
        assert_eq!(d.len(), 1, "{d:?}");
    }

    /// Ruling #439: an unknown top-level table or key is one E0940 at its
    /// name, naming the closest known table; the rest of the manifest stands.
    #[test]
    fn unknown_top_level_tables_are_reported() {
        let read_text = |text: &str| read(&SourceFile::new("agl.toml", text));
        let known = "[package]\nname = \"app\"\n[dependencies]\n[grants]\nforeign = [\"app\"]\n\
                     [protect]\npaths = [\"agl.toml\"]\n[foreign]\n[bootstrap.limits]\nsteps = 5\n";
        let (m, d) = read_text(known);
        assert!(m.is_some() && d.is_empty(), "{d:?}");
        for (body, at, says) in [
            // Fewest edits: not a subsequence of any table.
            (
                "[foriegn]\nsources = []\n",
                "foriegn",
                "table `foriegn`: did you mean `[foreign]`?",
            ),
            ("[xyz]\n", "xyz", "table `xyz`: did you mean `[grants]`?"),
            // A subsequence wins over fewer edits, the shortest table first.
            (
                "[grant]\n",
                "grant",
                "table `grant`: did you mean `[grants]`?",
            ),
            (
                "[deps]\n",
                "deps",
                "table `deps`: did you mean `[dependencies]`?",
            ),
            // `pe` is in `package`, `protect` and `dependencies`: the two
            // shortest tie, and the first known table takes it.
            ("[pe.x]\n", "pe", "table `pe`: did you mean `[package]`?"),
            (
                "pkg = 1\n",
                "pkg",
                "top-level key `pkg`: did you mean `[package]`?",
            ),
            // A key of a known table names that table.
            (
                "edition = 1\n",
                "edition",
                "top-level key `edition`: it belongs under `[package]`",
            ),
            (
                "link = []\n",
                "link",
                "top-level key `link`: it belongs under `[foreign]`",
            ),
            (
                "paths = []\n",
                "paths",
                "top-level key `paths`: it belongs under `[protect]`",
            ),
            (
                "limits = 1\n",
                "limits",
                "top-level key `limits`: it belongs under `[bootstrap]`",
            ),
            // A table keeps the closest-name rule: no table holds `link`'s
            // letters in order, and `grants` is fewest edits away.
            ("[link]\n", "link", "table `link`: did you mean `[grants]`?"),
        ] {
            let text = format!("{body}[package]\nname = \"app\"\n");
            let (m, d) = read_text(&text);
            assert!(m.is_some(), "{text}");
            assert_eq!(d.len(), 1, "{text}: {d:?}");
            let d = d.first().expect(&text);
            assert_eq!(d.code, "package-manifest-invalid");
            assert_eq!(text.get(d.span.range()), Some(at), "{text}");
            assert_eq!(d.message, format!("agl.toml has no {says}"), "{text}");
        }
        // With no `[package]`, an unknown table or key is the one root
        // cause: no second E0940 for the missing name.
        for text in ["[pkg]\nname = \"app\"\n", "name = \"app\"\n"] {
            let (m, d) = read_text(text);
            assert!(m.is_none());
            assert_eq!(d.len(), 1, "{text}: {d:?}");
        }
        // An unknown table beside an unreadable manifest is its own cause.
        let (m, d) = read_text("[package]\nname = \"a-b\"\n[x]\n");
        assert!(m.is_none());
        assert_eq!(d.len(), 2, "{d:?}");
    }

    #[test]
    fn keys_outside_dependencies_may_repeat_names() {
        let src = "[dependencies]\nb = 1\n[grants]\nb = 2\n";
        assert!(blank_repeated_handles(src).1.is_empty());
    }
}
