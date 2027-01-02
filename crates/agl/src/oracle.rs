//! `agl oracle-diff <rev>` (DOC-SPEC 3, "Loosened safeguards", and 14;
//! design 1092): the protected paths changed since a git revision, and the
//! safeguards the package has loosened since. It labels what a person should
//! approve, and blocks nothing.

use crate::git::{Commit, Touched};
use crate::{OK, REPORTED, USAGE, contracts, print_report};
use agl::driver::{package_reads, read_dependency};
use agl_check::build::{Build, Loaded, Source, load_build};
use agl_check::oracle::{Change, Side, Summary, diff};
use agl_check::{PackageSource, Report};
use serde_json::json;
use std::io::Write as _;
use std::path::Path;

/// The paths protected whatever the manifest says (OD-5).
const PROTECTED: &[&str] = &["agl.toml", "agl.lock", "spec/**"];

/// Lists what the package at `root` changed since `rev` that needs a
/// person's approval (with `json`, one object a line): exit 1 when there is
/// any. A package that does not check prints its diagnostics; a revision
/// that gives no package that checks is a usage error (OD-7).
pub(crate) fn run(root: &Path, rev: &str, json: bool) -> u8 {
    let new = match crate::query::load(root) {
        Ok(b) => b,
        Err(status) => return status,
    };
    match compare(root, rev, new) {
        Ok(found) => {
            print(&found, rev, json);
            if found.protected.is_empty() && found.loosened.is_empty() {
                OK
            } else {
                REPORTED
            }
        }
        Err(Stop::Usage(m)) => {
            errln!("agl: {m}");
            USAGE
        }
        Err(Stop::Report(report)) => {
            let status = print_report(&report, json);
            if status == OK { REPORTED } else { status }
        }
    }
}

/// Why there is no answer.
enum Stop {
    Usage(String),
    /// The package does not check.
    Report(Box<Report>),
}

impl From<String> for Stop {
    fn from(m: String) -> Stop {
        Stop::Usage(m)
    }
}

/// What a person should approve.
struct Found {
    protected: Vec<(String, Touched)>,
    loosened: Vec<Change>,
}

fn compare(root: &Path, rev: &str, new: Build) -> Result<Found, Stop> {
    let commit = Commit::open(root, rev)?;
    let was = package(&commit, ".", &package_reads)?
        .ok_or_else(|| format!("no agl.toml at `{rev}`, so there is no package to compare"))?;
    let mut patterns: Vec<String> = PROTECTED.iter().map(|p| (*p).to_string()).collect();
    patterns.extend(agl_check::protected_paths(&was.manifest));
    let manifest = root.join("agl.toml");
    let now = std::fs::read(&manifest).map_err(|e| format!("{}: {e}", manifest.display()))?;
    patterns.extend(agl_check::protected_paths(&now));
    let new = contracts::summary(new).map_err(Stop::Report)?;
    let old = old_summary(root, rev, &commit, was)?;
    let protected = (commit.touched(&patterns)?.into_iter())
        .filter(|(path, _)| patterns.iter().any(|p| matches(p, path)))
        .collect();
    Ok(Found {
        protected,
        loosened: diff(&old, &new),
    })
}

/// The package in directory `rel` of the commit, with the files whose
/// paths pass `keep`; `None` when it has no `agl.toml`.
fn package(
    commit: &Commit,
    rel: &str,
    keep: &dyn Fn(&str) -> bool,
) -> Result<Option<PackageSource>, String> {
    let Some(dir) = commit.inside(rel) else {
        return Ok(None);
    };
    let Some((_, manifest)) = commit.read(&dir, &|p| p == "agl.toml")?.pop() else {
        return Ok(None);
    };
    let files = commit.read(&dir, keep)?;
    Ok(Some(PackageSource { manifest, files }))
}

/// The summary of package `was` of the commit, its path dependencies read
/// there too, or from the disk when they are outside the repository.
fn old_summary(
    root: &Path,
    rev: &str,
    commit: &Commit,
    was: PackageSource,
) -> Result<Summary, String> {
    let root_abs = std::path::absolute(root).unwrap_or_else(|_| root.to_path_buf());
    let mut failed = None;
    let read = |source: &Source| -> Result<Option<Loaded>, String> {
        let Source::Path(rel) = source else {
            return Ok(None);
        };
        let Some(dir) = commit.inside(rel) else {
            return read_dependency(&root_abs, source);
        };
        if !commit.has(&dir) {
            return Err(format!(
                "the dependency at `{rel}` has no files at `{rev}`, so it cannot be compared: git does not track it, or it is a submodule"
            ));
        }
        let shipped = |p: &str| p.starts_with("src/") && package_reads(p);
        Ok(package(commit, rel, &shipped)?.map(|package| Loaded {
            source: source.clone(),
            package,
            hash: None,
        }))
    };
    let build = load_build(was, &root_abs.to_string_lossy(), &mut |source, _| {
        read(source).unwrap_or_else(|e| {
            failed.get_or_insert(e);
            None
        })
    });
    if let Some(e) = failed {
        return Err(e);
    }
    contracts::summary(build).map_err(|report| unchecked(rev, &report))
}

/// That the package does not check at `rev`, with the first reason.
fn unchecked(rev: &str, report: &Report) -> String {
    let mut all = (report.files.iter()).flat_map(|f| f.diagnostics.iter().map(move |d| (f, d)));
    let why = match all.next() {
        Some((f, d)) => {
            let at = f.file.line_col(d.span.start);
            let (path, code) = (f.file.name(), d.code);
            format!("`{code}` at {path}:{}:{}", at.line, at.col)
        }
        None => report.internal.join("; "),
    };
    format!("the package does not check at `{rev}`, so there is nothing to compare: {why}")
}

/// How many functions that take a capability type are named.
const MAX_TAKERS: usize = 10;

/// The first [`MAX_TAKERS`] of `names`, and how many more there are.
fn takers(names: &[String]) -> String {
    let shown: Vec<&str> = names.iter().take(MAX_TAKERS).map(String::as_str).collect();
    match names.len().saturating_sub(MAX_TAKERS) {
        0 if shown.is_empty() => "none".to_string(),
        0 => shown.join(", "),
        more => format!("{} and {more} more", shown.join(", ")),
    }
}

fn print(found: &Found, rev: &str, json: bool) {
    for (path, how) in &found.protected {
        if json {
            outln!(
                "{}",
                json!({ "row": "protected", "path": path, "change": how.as_str() })
            );
        } else {
            outln!("protected {path}: {}", how.as_str());
        }
    }
    for c in &found.loosened {
        let side = (c.side == Side::Old).then_some(rev);
        if json {
            let mut line = json!({
                    "row": c.row.as_str(),
                    "item": c.item,
                    "change": c.what,
                    "path": c.at.path,
                    "line": c.at.line,
                    "col": c.at.col,
                    "revision": side,
                    "before": c.before,
                    "after": c.after,
            });
            if let (Some(fields), Some(names)) = (line.as_object_mut(), &c.taken_by) {
                fields.insert("taken_by".to_string(), json!(names));
            }
            outln!("{line}");
            continue;
        }
        let side = side.map_or_else(String::new, |rev| format!("{rev}:"));
        let at = &c.at;
        outln!(
            "{side}{}:{}:{} {}: {}",
            at.path,
            at.line,
            at.col,
            c.item,
            c.what
        );
        if let Some(t) = &c.before {
            outln!("  before: {t}");
        }
        if let Some(t) = &c.after {
            outln!("  after:  {t}");
        }
        if let Some(names) = &c.taken_by {
            outln!("  taken by: {}", takers(names));
        }
    }
    let (paths, loosened) = (found.protected.len(), found.loosened.len());
    if !json && paths + loosened > 0 {
        let counted = |n: usize, one: &str| match n {
            0 => None,
            1 => Some(format!("1 {one}")),
            n => Some(format!("{n} {one}s")),
        };
        let parts = [
            counted(paths, "protected path"),
            counted(loosened, "loosened safeguard"),
        ];
        let parts: Vec<String> = parts.into_iter().flatten().collect();
        outln!("{} to approve: {}", paths + loosened, parts.join(", "));
    }
}

/// Whether pattern `pattern` of `[protect] paths` matches `path`, both
/// written with `/`: `**` is any number of whole segments, `*` and `?` are
/// any characters and any one of them inside a segment, and the rest is
/// itself.
fn matches(pattern: &str, path: &str) -> bool {
    let pattern: Vec<&str> = pattern.split('/').collect();
    let path: Vec<&str> = path.split('/').collect();
    wild(&pattern, &path, &|p| *p == "**", &|p, s| {
        let (p, s): (Vec<char>, Vec<char>) = (p.chars().collect(), s.chars().collect());
        wild(&p, &s, &|c| *c == '*', &|c, d| *c == '?' || c == d)
    })
}

/// Whether `pattern` matches all of `text`, where an element that is a
/// `star` stands for any run, and any other for one element that it is
/// `like`. At a mismatch the last star takes one more, so the time is at
/// most the product of the lengths.
fn wild<P, T>(
    pattern: &[P],
    text: &[T],
    star: &dyn Fn(&P) -> bool,
    like: &dyn Fn(&P, &T) -> bool,
) -> bool {
    let (mut p, mut t) = (0, 0);
    // Just after the last star, and how far into the text its run goes.
    let mut last: Option<(usize, usize)> = None;
    while let Some(x) = text.get(t) {
        match pattern.get(p) {
            Some(s) if star(s) => {
                p += 1;
                last = Some((p, t));
            }
            Some(one) if like(one, x) => {
                p += 1;
                t += 1;
            }
            _ => {
                let Some((after, run)) = last else {
                    return false;
                };
                (p, t) = (after, run + 1);
                last = Some((after, run + 1));
            }
        }
    }
    (pattern.get(p..).unwrap_or_default()).iter().all(star)
}

#[cfg(test)]
mod tests {
    use super::matches;

    #[test]
    fn two_stars_are_any_number_of_segments() {
        assert!(matches("spec/**", "spec/a.spec.agl"));
        assert!(matches("spec/**", "spec/a/b/c.agl"));
        assert!(!matches("spec/**", "src/spec/a.agl"));
        assert!(!matches("spec/**", "specs/a.agl"));
        assert!(matches("**/api.agli", "api.agli"));
        assert!(matches("**/api.agli", "src/a/api.agli"));
        assert!(!matches("**/api.agli", "src/api.agli/x"));
        assert!(matches("a/**/b/**/c", "a/b/x/b/c"));
        assert!(!matches("a/**/b/**/c", "a/x/c"));
        assert!(matches("**", "a/b"));
    }

    #[test]
    fn one_star_and_a_question_mark_stay_in_a_segment() {
        assert!(matches("docs/*.md", "docs/a.md"));
        assert!(!matches("docs/*.md", "docs/in/a.md"));
        assert!(matches("*", "a"));
        assert!(!matches("*", "a/b"));
        assert!(matches("v?.txt", "v1.txt"));
        assert!(!matches("v?.txt", "v10.txt"));
        assert!(!matches("v?.txt", "v.txt"));
        assert!(!matches("a?b", "a/b"));
        assert!(matches("a*b*c", "axbxbc"));
        assert!(matches("?", "é"));
    }

    #[test]
    fn everything_else_is_itself() {
        assert!(matches("agl.toml", "agl.toml"));
        assert!(!matches("agl.toml", "aglxtoml"));
        assert!(!matches("agl.toml", "sub/agl.toml"));
        assert!(matches("[a]{b}", "[a]{b}"));
        assert!(!matches("[a]", "a"));
        assert!(!matches("", "a"));
    }

    /// A pattern of many stars costs no more than the product of the
    /// lengths.
    #[test]
    fn many_stars_end() {
        let pattern = "*a".repeat(200) + "b";
        assert!(!matches(&pattern, &"a".repeat(5000)));
    }
}
