//! Modules (spec section 3): a module is a directory under `src/`, and its
//! path is the package name followed by that directory path. E0150.

use crate::Unit;
use crate::manifest::is_module_name;
use agl_syntax::{Applicability, Diagnostic, SyntaxKind};
use std::collections::HashMap;

pub(crate) struct Module {
    /// The dotted path the module's directory gives it.
    pub(crate) path: String,
    pub(crate) files: Vec<usize>,
}

pub(crate) struct Package {
    pub(crate) modules: Vec<Module>,
    /// For each unit, the index of its module.
    pub(crate) module_of: Vec<usize>,
    pub(crate) by_path: HashMap<String, usize>,
    /// E0150, by unit index.
    pub(crate) diagnostics: Vec<(usize, Diagnostic)>,
    /// For each unit, whether it is a test file (DOC-SPEC 12).
    pub(crate) test_file: Vec<bool>,
}

impl Package {
    /// Whether code in `unit` may use an item declared in `decl`: anything
    /// may, except an item of a test file, which only the test files of its
    /// own module may use (E0801, decision TS-3).
    pub(crate) fn may_use(&self, unit: usize, decl: usize) -> bool {
        let test = |u: usize| self.test_file.get(u).copied().unwrap_or(false);
        !test(decl) || (test(unit) && self.module_of.get(unit) == self.module_of.get(decl))
    }
}

/// Whether `path` names a test file: `src/…/<name>_test.agl`, a sibling of
/// its module's other files (DOC-SPEC 12, decision TS-1).
pub(crate) fn is_test_path(path: &str) -> bool {
    path.starts_with("src/")
        && path
            .rsplit('/')
            .next()
            .and_then(|f| f.strip_suffix("_test.agl"))
            .is_some_and(|stem| !stem.is_empty())
}

/// The directory segments of `src/a/b/x.agl`: `["a", "b"]`.
fn dir_segments(path: &str) -> Vec<&str> {
    let mut parts: Vec<&str> = path.split('/').collect();
    parts.pop();
    if parts.first() == Some(&"src") {
        parts.remove(0);
    }
    parts
}

/// Groups the units into modules and checks each `module` line.
pub(crate) fn build(package: &str, units: &[Unit]) -> Package {
    let mut pkg = Package {
        modules: Vec::new(),
        module_of: Vec::with_capacity(units.len()),
        by_path: HashMap::new(),
        diagnostics: Vec::new(),
        test_file: Vec::with_capacity(units.len()),
    };
    for (i, u) in units.iter().enumerate() {
        pkg.test_file.push(is_test_path(u.file.name()));
        let segs = dir_segments(u.file.name());
        let valid = segs.iter().all(|s| is_module_name(s));
        let path = std::iter::once(package)
            .chain(segs.iter().copied())
            .collect::<Vec<_>>()
            .join(".");
        let m = *pkg.by_path.entry(path.clone()).or_insert_with(|| {
            pkg.modules.push(Module {
                path: path.clone(),
                files: Vec::new(),
            });
            pkg.modules.len() - 1
        });
        if let Some(module) = pkg.modules.get_mut(m) {
            module.files.push(i);
        }
        pkg.module_of.push(m);
        if let Some(d) = check_module_line(u, &path, valid) {
            pkg.diagnostics.push((i, d));
        }
    }
    pkg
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
    if valid {
        Some(
            Diagnostic::error(
                "E0150",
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
            "E0150",
            span,
            format!(
                "`{dir}/` is not a module path: each directory under `src/` must be a module \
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
    }

    #[test]
    fn test_paths() {
        assert!(is_test_path("src/main_test.agl"));
        assert!(is_test_path("src/a/b/x_test.agl"));
        assert!(!is_test_path("src/_test.agl"));
        assert!(!is_test_path("src/test.agl"));
        assert!(!is_test_path("src/a/_test.agl"));
        assert!(!is_test_path("main_test.agl"));
        assert!(!is_test_path("spec/x_test.agl"));
        assert!(!is_test_path("src/x_test.agl.bak"));
    }
}
