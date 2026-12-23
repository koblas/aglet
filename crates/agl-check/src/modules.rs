//! Modules (spec section 3): a module is a directory under `src/`, and its
//! path is the package name followed by that directory path. A directory
//! under `spec/` is a module too, `<package>.spec…`, of test files only
//! (spec section 12). E0150.

use crate::Unit;
use crate::manifest::is_module_name;
use agl_syntax::{Applicability, Diagnostic, SyntaxKind};
use std::collections::HashMap;

pub(crate) struct Module {
    /// The dotted path the module's directory gives it.
    pub(crate) path: String,
    pub(crate) files: Vec<usize>,
    /// The package it belongs to: an index into [`Package::members`].
    pub(crate) package: usize,
}

/// One package of the program: the one being checked (index 0), or a
/// dependency that loaded (design 62, decision LK-12).
#[derive(Clone, Debug, Default)]
pub(crate) struct Member {
    /// Its `[package] name`, the first segment of its module paths.
    pub(crate) name: String,
    /// Its declared handles, each with the index of its package when that
    /// package loaded.
    pub(crate) handles: HashMap<String, Option<usize>>,
    /// Its directory relative to the root, which names its files in a
    /// report; empty for the package being checked.
    pub(crate) dir: String,
    /// Whether a dependency it gives by a path did not load: a report at
    /// the root's entry, or `agl api`, which loads none.
    pub(crate) path_unloaded: bool,
}

/// The modules of a program: the package being checked and the
/// dependencies that loaded, each module keyed by its package.
pub(crate) struct Package {
    pub(crate) modules: Vec<Module>,
    /// For each unit, the index of its module.
    pub(crate) module_of: Vec<usize>,
    /// The modules, by package and path.
    pub(crate) by_path: HashMap<(usize, String), usize>,
    pub(crate) members: Vec<Member>,
    /// E0150, by unit index.
    pub(crate) diagnostics: Vec<(usize, Diagnostic)>,
    /// For each unit, what kind of file it is (DOC-SPEC 12).
    pub(crate) kind: Vec<FileKind>,
    /// For each unit, whether it holds the doc-comment examples of a
    /// shipped file: a test file that sees only what that file sees.
    pub(crate) shipped_examples: Vec<bool>,
}

/// What a source file is for (DOC-SPEC 12, decisions TS-1 and TS-12).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FileKind {
    /// An ordinary file under `src/`, part of builds.
    Shipped,
    /// `src/…/<name>_test.agl`, a sibling of its module's other files.
    UnitTest,
    /// Any file under `spec/` but an integration test file.
    Spec,
    /// `spec/…/<name>.integration.agl`: may use the real `Io`.
    Integration,
}

impl FileKind {
    pub(crate) fn of(path: &str) -> FileKind {
        let file = path.rsplit('/').next().unwrap_or_default();
        let stem_before = |suffix: &str| file.strip_suffix(suffix).is_some_and(|s| !s.is_empty());
        if path.starts_with("spec/") {
            if stem_before(".integration.agl") {
                FileKind::Integration
            } else {
                FileKind::Spec
            }
        } else if path.starts_with("src/") && stem_before("_test.agl") {
            FileKind::UnitTest
        } else {
            FileKind::Shipped
        }
    }

    pub(crate) fn is_test(self) -> bool {
        self != FileKind::Shipped
    }

    /// Whether a bench may live in a file of this kind: one under `spec/`.
    pub(crate) fn holds_bench(self) -> bool {
        matches!(self, FileKind::Spec | FileKind::Integration)
    }
}

/// Whether `path` lies in the reserved `src/spec/` tree (decision TS-14).
pub(crate) fn in_reserved_tree(path: &str) -> bool {
    root_of(path) == "src" && dir_segments(path).first() == Some(&"spec")
}

#[cfg(test)]
thread_local! {
    /// How many times [`Package::deepest_path`] ran on this thread.
    pub(crate) static DEEPEST_PATH: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Package {
    /// The most segments in any module path of the program. Reads every
    /// path, so it is asked once a run, not once a file.
    pub(crate) fn deepest_path(&self) -> usize {
        #[cfg(test)]
        DEEPEST_PATH.with(|c| c.set(c.get() + 1));
        let depths = self.by_path.keys().map(|(_, p)| p.split('.').count());
        depths.max().unwrap_or(0)
    }

    /// The package `unit` belongs to.
    pub(crate) fn package_of(&self, unit: usize) -> usize {
        self.module_of
            .get(unit)
            .and_then(|&m| self.modules.get(m))
            .map_or(0, |m| m.package)
    }

    /// The module a file of `package` names by the dotted path `written`:
    /// under the package's own name, or under one of its handles whose
    /// package loaded, which stands for that package's name (DOC-SPEC 3,
    /// "Handles").
    pub(crate) fn resolve(&self, package: usize, written: &str) -> Option<usize> {
        let member = self.members.get(package)?;
        let (first, rest) = match written.split_once('.') {
            Some((f, r)) => (f, Some(r)),
            None => (written, None),
        };
        let (target, name) = if first == member.name {
            (package, first)
        } else {
            let q = (*member.handles.get(first)?)?;
            (q, self.members.get(q)?.name.as_str())
        };
        let path = match rest {
            Some(r) => format!("{name}.{r}"),
            None => name.to_string(),
        };
        self.by_path.get(&(target, path)).copied()
    }

    /// How a file of `package` writes the path of module `m`: through a
    /// handle when `m` is another package's.
    // reason: the @deprecated inline fix (#634 phase B) qualifies items with it.
    #[allow(dead_code)]
    pub(crate) fn written_path(&self, package: usize, m: usize) -> String {
        let Some(md) = self.modules.get(m) else {
            return String::new();
        };
        if md.package == package {
            return md.path.clone();
        }
        let (Some(member), Some(owner)) = (self.members.get(package), self.members.get(md.package))
        else {
            return md.path.clone();
        };
        let mut handles: Vec<&String> = member
            .handles
            .iter()
            .filter(|(_, q)| **q == Some(md.package))
            .map(|(h, _)| h)
            .collect();
        handles.sort();
        match (handles.first(), md.path.strip_prefix(owner.name.as_str())) {
            (Some(h), Some(rest)) => format!("{h}{rest}"),
            _ => md.path.clone(),
        }
    }

    /// Whether `unit` is a test file: builds leave it out.
    pub(crate) fn is_test(&self, unit: usize) -> bool {
        self.kind.get(unit).is_some_and(|k| k.is_test())
    }

    /// Whether `unit` is an integration test file.
    pub(crate) fn is_integration(&self, unit: usize) -> bool {
        self.kind.get(unit) == Some(&FileKind::Integration)
    }

    /// Whether every file of module `m` is a test file, so that no other
    /// module may use any of its items (E0801).
    pub(crate) fn is_test_module(&self, m: usize) -> bool {
        self.modules
            .get(m)
            .is_some_and(|m| m.files.iter().all(|&f| self.is_test(f)))
    }

    /// The code for a use, from `unit`, of an item declared in `decl`: E0801
    /// when `decl` is a test file `unit` may not reach (decision TS-3), and
    /// E0821 when it is an integration test file and `unit` is not one
    /// (decision TS-15). Each use is reported, as for any unknown name.
    pub(crate) fn test_use(&self, unit: usize, decl: usize) -> Option<&'static str> {
        if !self.may_use(unit, decl) {
            Some("test-item-use-forbidden")
        } else if self.is_integration(decl) && !self.is_integration(unit) {
            Some("test-integration-item-forbidden")
        } else {
            None
        }
    }

    /// Whether code in `unit` may use an item declared in `decl`: anything
    /// may, except an item of a test file, which only the test files of its
    /// own module may use (E0801, decision TS-3). A shipped file's examples
    /// see what the shipped file sees.
    pub(crate) fn may_use(&self, unit: usize, decl: usize) -> bool {
        let shipped_view = self.shipped_examples.get(unit) == Some(&true);
        !self.is_test(decl)
            || (self.is_test(unit)
                && !shipped_view
                && self.module_of.get(unit) == self.module_of.get(decl))
    }
}

/// Whether `path` is a source file of a package: `src/**/*.agl`, or
/// `spec/**/*.agl` (decision TS-12).
pub fn is_source_path(path: &str) -> bool {
    (path.starts_with("src/") || path.starts_with("spec/")) && path.ends_with(".agl")
}

/// The top directory of a package-relative path, `src` or `spec`.
fn root_of(path: &str) -> &str {
    path.split_once('/').map_or("src", |(r, _)| r)
}

/// The module segments of a path: `src/a/b/x.agl` gives `["a", "b"]`, and
/// `spec/a/x.spec.agl` gives `["spec", "a"]`.
pub(crate) fn dir_segments(path: &str) -> Vec<&str> {
    let mut parts: Vec<&str> = path.split('/').collect();
    parts.pop();
    if parts.first() == Some(&"src") {
        parts.remove(0);
    }
    parts
}

/// The path of the module that file `path` of package `package` is in:
/// `app` for `src/main.agl`, `app.a.b` for `src/a/b/x.agl`.
pub(crate) fn module_path(package: &str, path: &str) -> String {
    std::iter::once(package)
        .chain(dir_segments(path))
        .collect::<Vec<_>>()
        .join(".")
}

/// Groups the units into modules and checks each `module` line. A directory
/// under `src/spec/` would share its path with one under `spec/`, so it is
/// reserved: it gets a module of its own, out of `by_path`, and `src/spec/`
/// gets one E0150, at its first file with a `module` line (decision TS-14).
pub(crate) fn build(members: Vec<Member>, units: &[Unit]) -> Package {
    let mut pkg = Package {
        modules: Vec::new(),
        module_of: Vec::with_capacity(units.len()),
        by_path: HashMap::new(),
        members,
        diagnostics: Vec::new(),
        kind: units.iter().map(Unit::kind).collect(),
        shipped_examples: units
            .iter()
            .map(|u| u.synthetic.as_ref().is_some_and(|s| s.from_shipped))
            .collect(),
    };
    // Reserved `src/spec/…` directories, by module path.
    let mut reserved: HashMap<(usize, String), usize> = HashMap::new();
    // `src/spec/` is reported once, at the first file under it that has a
    // `module` line: renaming it clears every directory below.
    let mut reserved_done = false;
    for (i, u) in units.iter().enumerate() {
        let name = u.file.name();
        let segs = dir_segments(name);
        let valid = segs.iter().all(|s| is_module_name(s));
        let package = pkg.members.get(u.package).map_or("", |m| m.name.as_str());
        let path = module_path(package, name);
        let is_reserved = in_reserved_tree(name);
        let table = if is_reserved {
            &mut reserved
        } else {
            &mut pkg.by_path
        };
        let m = *table.entry((u.package, path.clone())).or_insert_with(|| {
            pkg.modules.push(Module {
                path: path.clone(),
                files: Vec::new(),
                package: u.package,
            });
            pkg.modules.len() - 1
        });
        if let Some(module) = pkg.modules.get_mut(m) {
            module.files.push(i);
        }
        pkg.module_of.push(m);
        let d = if is_reserved {
            if reserved_done {
                None
            } else {
                let d = reserved_dir(u, package);
                reserved_done = d.is_some();
                d
            }
        } else {
            check_module_line(u, &path, valid)
        };
        if let Some(d) = d {
            pkg.diagnostics.push((i, d));
        }
    }
    pkg
}

/// E0150 for `src/spec/`, whose module path, `<package>.spec`, is the one
/// `spec/` has.
fn reserved_dir(u: &Unit, package: &str) -> Option<Diagnostic> {
    let ast = u.ast()?;
    let root = ast.tree().root()?;
    let decl = ast.node_of(root, SyntaxKind::ModuleDecl)?;
    let span = ast.span(ast.node_of(decl, SyntaxKind::ModPath)?);
    Some(Diagnostic::error(
        "name-spec-directory-forbidden",
        span,
        format!(
            "`src/spec/` cannot hold modules: `{package}.spec` is the module of the test files \
             in `spec/`; rename the directory"
        ),
    ))
}

fn check_module_line(u: &Unit, expected: &str, valid: bool) -> Option<Diagnostic> {
    let ast = u.ast()?;
    let root = ast.tree().root()?;
    let decl = ast.node_of(root, SyntaxKind::ModuleDecl)?;
    let mod_path = ast.node_of(decl, SyntaxKind::ModPath)?;
    let written = ast
        .tokens(mod_path)
        .map(|t| ast.text(t))
        .collect::<Vec<_>>()
        .join("");
    if written == expected {
        return None;
    }
    let span = ast.span(mod_path);
    let dir = u
        .file
        .name()
        .rsplit_once('/')
        .map_or("src", |(d, _)| d)
        .to_string();
    let root = root_of(u.file.name());
    if valid {
        Some(
            Diagnostic::error(
                "name-module-line-mismatch",
                span,
                format!("a file in `{dir}/` belongs to module `{expected}`, not `{written}`"),
            )
            .with_replacement(
                format!("write `module {expected}`"),
                Applicability::Safe,
                expected,
            ),
        )
    } else {
        Some(Diagnostic::error(
            "name-module-directory-invalid",
            span,
            format!(
                "`{dir}/` is not a module path: each directory under `{root}/` must be a module \
                 name (`[a-z_][a-z0-9_]*`, not a reserved word); rename the directory"
            ),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directory_segments() {
        assert_eq!(dir_segments("src/main.agl"), Vec::<&str>::new());
        assert_eq!(dir_segments("src/a/b/x.agl"), vec!["a", "b"]);
        assert_eq!(dir_segments("spec/x.spec.agl"), vec!["spec"]);
        assert_eq!(dir_segments("spec/a/x.spec.agl"), vec!["spec", "a"]);
    }

    #[test]
    fn file_kinds() {
        use FileKind::*;
        let cases = [
            ("src/main.agl", Shipped),
            ("src/main_test.agl", UnitTest),
            ("src/a/b/x_test.agl", UnitTest),
            ("src/_test.agl", Shipped),
            ("src/test.agl", Shipped),
            ("src/a/_test.agl", Shipped),
            ("main_test.agl", Shipped),
            ("src/x_test.agl.bak", Shipped),
            ("src/x.integration.agl", Shipped),
            ("spec/x.spec.agl", Spec),
            ("spec/helpers.agl", Spec),
            ("spec/x_test.agl", Spec),
            ("spec/a/x.integration.agl", Integration),
            ("spec/.integration.agl", Spec),
        ];
        for (path, kind) in cases {
            assert_eq!(FileKind::of(path), kind, "{path}");
        }
    }

    #[test]
    fn source_paths() {
        assert!(is_source_path("src/main.agl"));
        assert!(is_source_path("spec/a/x.spec.agl"));
        assert!(!is_source_path("main.agl"));
        assert!(!is_source_path("docs/x.agl"));
        assert!(!is_source_path("src/api.agli"));
    }
}
