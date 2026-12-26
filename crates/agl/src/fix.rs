//! The passes of `agl fix` (spec section 14, design 066): the edits, without
//! the command's flags and printing.

use crate::driver;
use agl_syntax::{Diagnostic, diag};
use std::path::Path;

/// A backstop on `agl fix`'s passes. Nested fixes land one level a pass
/// (an inner fix overlaps the outer one and waits), so a pass count is no
/// measure of a fault; a file that comes back to a text it had is. This
/// only stops a fix that keeps growing its file without repeating.
pub const MAX_PASSES: usize = 100;

/// Fixes the package at `root`, which has an `agl.toml`: applies, in each
/// `src/` and `spec/` file, one fix of each diagnostic (a `review` one only
/// with `review`), and repeats until a pass changes nothing. A failure is the
/// lines that say what could not be read or written.
pub fn fix(root: &Path, review: bool) -> FixOutcome<Vec<String>> {
    let mut check = || check(root);
    let mut write = |name: &str, text: &str| {
        let path = root.join(name);
        driver::replace_file(&path, text).map_err(|e| vec![format!("{}: {e}", path.display())])
    };
    fix_package(&mut check, &mut write, review)
}

/// The check `agl fix` repairs: `agl check`'s, without the diagnostics
/// about dependencies, which no edit of the package's files fixes.
fn check(root: &Path) -> Result<agl_check::Report, Vec<String>> {
    let src = driver::read_package(root, &root.join("agl.toml")).map_err(|e| vec![e])?;
    let build = driver::load_with_dependencies(root, src)?;
    let mut report = agl_check::build::check_build(build);
    if let Some(manifest) = report.files.first_mut() {
        manifest
            .diagnostics
            .retain(|d| !agl_check::build::is_build_diagnostic(d.code));
    }
    Ok(report)
}

/// What [`fix_package`] did: the files it rewrote, by path, and how it
/// stopped.
pub struct FixOutcome<E> {
    pub fixed: std::collections::BTreeSet<String>,
    pub end: FixEnd<E>,
}

pub enum FixEnd<E> {
    /// A pass changed nothing; the report of the text as it now is.
    Settled(agl_check::Report),
    /// A fix would bring a file back to a text it had, or the backstop
    /// was reached.
    Unsettled,
    /// Reading or writing failed: why.
    Failed(E),
}

/// The passes of `agl fix`: `check` reads and checks the package, and
/// `write` replaces one file's text. A file is only rewritten from a
/// report of its current text, so no span meets text it was not computed
/// for.
fn fix_package<E>(
    check: &mut dyn FnMut() -> Result<agl_check::Report, E>,
    write: &mut dyn FnMut(&str, &str) -> Result<(), E>,
    review: bool,
) -> FixOutcome<E> {
    let mut fixed = std::collections::BTreeSet::new();
    // Every text each file has had, so a cycle is seen when it closes.
    let mut seen: std::collections::HashMap<String, std::collections::HashSet<String>> =
        std::collections::HashMap::new();
    for pass in 0..=MAX_PASSES {
        let report = match check() {
            Ok(r) => r,
            Err(why) => {
                return FixOutcome {
                    fixed,
                    end: FixEnd::Failed(why),
                };
            }
        };
        let mut changes = Vec::new();
        for f in &report.files {
            let name = f.file.name();
            if !agl_check::is_source_path(name) {
                continue;
            }
            let fixes = chosen_fixes(&f.diagnostics, review);
            if fixes.is_empty() {
                continue;
            }
            let text = diag::apply_fixes(f.file.text(), &fixes);
            if text == f.file.text() {
                continue;
            }
            let had = seen.entry(name.to_string()).or_default();
            had.insert(f.file.text().to_string());
            if !had.insert(text.clone()) {
                return FixOutcome {
                    fixed,
                    end: FixEnd::Unsettled,
                };
            }
            changes.push((name.to_string(), text));
        }
        if changes.is_empty() {
            return FixOutcome {
                fixed,
                end: FixEnd::Settled(report),
            };
        }
        // The check after the last pass allowed still found work: stop
        // before writing it.
        if pass == MAX_PASSES {
            break;
        }
        for (name, text) in changes {
            if let Err(why) = write(&name, &text) {
                return FixOutcome {
                    fixed,
                    end: FixEnd::Failed(why),
                };
            }
            fixed.insert(name);
        }
    }
    FixOutcome {
        fixed,
        end: FixEnd::Unsettled,
    }
}

/// One fix per diagnostic, in report order: its first `safe` fix, else,
/// with `review`, its first `review` fix. A diagnostic's fixes are
/// alternatives (E0052 offers `&&` or parentheses), so at most one applies.
fn chosen_fixes(diags: &[Diagnostic], review: bool) -> Vec<&[diag::Edit]> {
    fn first(a: diag::Applicability, d: &Diagnostic) -> Option<&diag::Fix> {
        d.fixes.iter().find(|f| f.applicability == a)
    }
    diags
        .iter()
        .filter_map(|d| {
            first(diag::Applicability::Safe, d)
                .or_else(|| first(diag::Applicability::Review, d).filter(|_| review))
        })
        .map(|f| f.edits.as_slice())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use agl_syntax::diag::{Applicability, Edit, Fix};
    use agl_syntax::{SourceFile, Span};

    fn fix(a: Applicability, at: u32, replace: &str) -> Fix {
        Fix {
            title: String::new(),
            applicability: a,
            edits: vec![Edit {
                span: Span { start: at, end: at },
                replace: replace.into(),
            }],
        }
    }

    fn diag_with(fixes: Vec<Fix>) -> Diagnostic {
        let mut d = Diagnostic::error("import-name-unused", Span { start: 0, end: 0 }, "m");
        d.fixes = fixes;
        d
    }

    fn report(text: &str, diags: Vec<Diagnostic>) -> agl_check::Report {
        report_of(vec![("src/main.agl", text, diags)])
    }

    fn report_of(files: Vec<(&str, &str, Vec<Diagnostic>)>) -> agl_check::Report {
        agl_check::Report {
            files: files
                .into_iter()
                .map(|(name, text, diagnostics)| agl_check::FileReport {
                    file: SourceFile::new(name, text),
                    diagnostics,
                })
                .collect(),
            ..Default::default()
        }
    }

    fn safe(at: u32, replace: &str) -> Diagnostic {
        diag_with(vec![fix(Applicability::Safe, at, replace)])
    }

    #[test]
    fn a_failed_write_keeps_the_files_already_written() {
        let mut check = || {
            Ok(report_of(vec![
                ("src/a.agl", "x", vec![safe(0, "y")]),
                ("src/b.agl", "x", vec![safe(0, "y")]),
            ]))
        };
        let mut write = |name: &str, _: &str| {
            if name == "src/b.agl" {
                Err("no")
            } else {
                Ok(())
            }
        };
        let out = fix_package::<&str>(&mut check, &mut write, false);
        assert!(matches!(out.end, FixEnd::Failed("no")));
        assert_eq!(out.fixed.into_iter().collect::<Vec<_>>(), ["src/a.agl"]);
    }

    #[test]
    fn a_failed_check_on_a_later_pass_keeps_the_files_already_written() {
        let mut passes = 0;
        let mut check = || {
            passes += 1;
            if passes == 1 {
                Ok(report("x", vec![safe(0, "y")]))
            } else {
                Err("no")
            }
        };
        let mut write = |_: &str, _: &str| Ok(());
        let out = fix_package::<&str>(&mut check, &mut write, false);
        assert!(matches!(out.end, FixEnd::Failed("no")));
        assert_eq!(out.fixed.len(), 1);
    }

    #[test]
    fn a_fix_that_changes_nothing_writes_nothing() {
        // `x` replaced by `x`, and a fix to `agl.toml`, which is never written.
        let same = diag_with(vec![Fix {
            title: String::new(),
            applicability: Applicability::Safe,
            edits: vec![Edit {
                span: Span { start: 0, end: 1 },
                replace: "x".into(),
            }],
        }]);
        let mut check = || {
            Ok(report_of(vec![
                ("agl.toml", "x", vec![safe(0, "y")]),
                ("src/main.agl", "x", vec![same.clone()]),
            ]))
        };
        let mut writes = 0;
        let mut write = |_: &str, _: &str| {
            writes += 1;
            Ok(())
        };
        let out = fix_package::<&str>(&mut check, &mut write, false);
        assert!(matches!(out.end, FixEnd::Settled(_)));
        assert!(out.fixed.is_empty());
        assert_eq!(writes, 0);
    }

    #[test]
    fn a_safe_fix_wins_over_an_earlier_review_one() {
        let d = diag_with(vec![
            fix(Applicability::Review, 0, "r"),
            fix(Applicability::Safe, 0, "s"),
        ]);
        let got = chosen_fixes(std::slice::from_ref(&d), true);
        assert_eq!(got, [&d.fixes[1].edits[..]]);
        let only_review = diag_with(vec![
            fix(Applicability::Review, 0, "a"),
            fix(Applicability::Review, 0, "b"),
        ]);
        let got = chosen_fixes(std::slice::from_ref(&only_review), true);
        assert_eq!(got, [&only_review.fixes[0].edits[..]]);
        assert!(chosen_fixes(std::slice::from_ref(&only_review), false).is_empty());
    }

    #[test]
    fn fixes_that_undo_each_other_are_reported() {
        // The checker keeps offering the fix whatever was written.
        let mut check = || {
            Ok(report(
                "x",
                vec![diag_with(vec![fix(Applicability::Safe, 0, "y")])],
            ))
        };
        let mut writes = 0;
        let mut write = |_: &str, _: &str| {
            writes += 1;
            Ok(())
        };
        let out = fix_package::<&str>(&mut check, &mut write, false);
        assert!(matches!(out.end, FixEnd::Unsettled));
        assert_eq!(writes, 1);
        assert_eq!(out.fixed.into_iter().collect::<Vec<_>>(), ["src/main.agl"]);
    }

    #[test]
    fn a_fix_that_grows_its_file_for_ever_stops_at_the_backstop() {
        let text = std::cell::RefCell::new(String::from("x"));
        let mut check = || Ok(report(&text.borrow(), vec![safe(0, "y")]));
        let mut writes = 0;
        let mut write = |_: &str, t: &str| {
            writes += 1;
            *text.borrow_mut() = t.to_string();
            Ok(())
        };
        let out = fix_package::<&str>(&mut check, &mut write, false);
        assert!(matches!(out.end, FixEnd::Unsettled));
        assert_eq!(writes, MAX_PASSES);
    }

    #[test]
    fn fixing_stops_when_a_pass_changes_nothing() {
        let mut passes = 0;
        let mut check = || {
            passes += 1;
            let diags = if passes == 1 {
                vec![diag_with(vec![fix(Applicability::Safe, 0, "y")])]
            } else {
                Vec::new()
            };
            Ok(report("x", diags))
        };
        let mut write = |_: &str, _: &str| Ok(());
        let out = fix_package::<&str>(&mut check, &mut write, false);
        assert!(matches!(out.end, FixEnd::Settled(_)));
        assert_eq!(passes, 2);
    }
}
