//! Loading a package and linking a program, shared by the `agl` binary
//! and the suites that run `main` in-process (design 715): reading the
//! package and its path dependencies (design 62), checking and lowering
//! them (decision LK-52), and linking the emitted module with the runtime
//! (design 707). Nothing here prints; each failure is returned as the
//! text `agl` would print.

pub use crate::build::Level;
pub use agl_check::Checks;
use agl_syntax::{Child, Parsed, Punct, Span, SyntaxKind, TokenKind};
use std::path::{Path, PathBuf};

/// Why [`load`] gave no program.
#[derive(Debug)]
pub enum LoadError {
    /// The package could not be read: the messages, each printed as
    /// `agl: <message>`, exit 2.
    Read(Vec<String>),
    /// The package has diagnostics: the report to print.
    Report(Box<agl_check::Report>),
}

/// The package at `root` checked and lowered with its dependencies, to a
/// program that runs `checks`: the
/// code runs against the lowered build, dependency code included
/// (decision LK-52). Layout is not judged (spec section 14). Reuses what
/// earlier runs on the package kept ([`crate::cache`]).
pub fn load(
    root: &Path,
    checks: Checks,
) -> Result<(agl_check::Report, agl_ir::Program), LoadError> {
    let manifest = root.join("agl.toml");
    if !manifest.is_file() {
        return Err(LoadError::Read(vec![format!(
            "{}: not a package (no agl.toml)",
            root.display()
        )]));
    }
    let src = read_package(root, &manifest).map_err(|e| LoadError::Read(vec![e]))?;
    let build = load_with_dependencies(root, src).map_err(LoadError::Read)?;
    let (report, program) = crate::cache::lower(root, build, checks);
    match program {
        Some(program) => Ok((report, program)),
        None => Err(LoadError::Report(Box::new(report))),
    }
}

/// The `src/` and `spec/` files of the package at `root`, with its
/// manifest at `manifest`. `Err` names the file that could not be read,
/// or says there are none.
pub fn read_package(root: &Path, manifest: &Path) -> Result<agl_check::PackageSource, String> {
    let manifest = std::fs::read(manifest).map_err(|e| format!("{}: {e}", manifest.display()))?;
    let mut files = Vec::new();
    let paths = agl_files(&root.join("src"))
        .into_iter()
        .chain(agl_files(&root.join("spec")));
    for path in paths {
        let Some(rel) = relative(root, &path) else {
            continue;
        };
        if !agl_check::is_source_path(&rel) {
            continue;
        }
        let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        files.push((rel, bytes));
    }
    if files.is_empty() {
        return Err(format!(
            "no .agl files under {}/src or spec",
            root.display()
        ));
    }
    Ok(agl_check::PackageSource { manifest, files })
}

/// The build of the package at `root`: it and the path dependencies its
/// manifests reach (design 62). `Err` names each dependency file that
/// exists but could not be read.
pub fn load_with_dependencies(
    root: &Path,
    src: agl_check::PackageSource,
) -> Result<agl_check::build::Build, Vec<String>> {
    let root_abs = std::path::absolute(root).unwrap_or_else(|_| root.to_path_buf());
    let mut failed = Vec::new();
    let build = agl_check::build::load_build(src, &root_abs.to_string_lossy(), &mut |s, _| {
        read_dependency(&root_abs, s).unwrap_or_else(|e| {
            failed.push(e);
            None
        })
    });
    if failed.is_empty() {
        Ok(build)
    } else {
        Err(failed)
    }
}

/// A path dependency of the package at `root`: its `agl.toml` and its
/// `src/**/*.agl` files (design 62). `Ok(None)` when there is no
/// `agl.toml` there, and for a git package, which is not read before step
/// 3; `Err` names a file that exists but could not be read.
pub fn read_dependency(
    root: &Path,
    source: &agl_check::build::Source,
) -> Result<Option<agl_check::build::Loaded>, String> {
    let agl_check::build::Source::Path(rel) = source else {
        return Ok(None);
    };
    let dir = root.join(rel);
    let path = dir.join("agl.toml");
    let manifest = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let mut files = Vec::new();
    for path in agl_files(&dir.join("src")) {
        let Some(rel) = relative(&dir, &path) else {
            continue;
        };
        if !agl_check::is_source_path(&rel) {
            continue;
        }
        let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        files.push((rel, bytes));
    }
    Ok(Some(agl_check::build::Loaded {
        source: source.clone(),
        package: agl_check::PackageSource { manifest, files },
        hash: None,
    }))
}

/// Every `.agl` file under `root`, sorted; `root` itself when it is a
/// file. Symlinked directories are not followed, so a link cycle cannot
/// repeat files.
pub fn agl_files(root: &Path) -> Vec<PathBuf> {
    files_where(root, &|name| name.ends_with(".agl"))
}

/// Every file under `root` whose name passes `keep`, sorted, skipping
/// hidden directories and `target`. `root` itself when it is a file.
pub fn files_where(root: &Path, keep: &dyn Fn(&str) -> bool) -> Vec<PathBuf> {
    fn walk(dir: &Path, keep: &dyn Fn(&str) -> bool, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let Ok(kind) = e.file_type() else { continue };
            let name = e.file_name();
            let name = name.to_string_lossy();
            if kind.is_dir() {
                if !skipped_dir(&name) {
                    walk(&e.path(), keep, out);
                }
            } else if keep(&name) {
                out.push(e.path());
            }
        }
    }
    let mut out = Vec::new();
    if root.is_file() {
        out.push(root.to_path_buf());
    } else {
        walk(root, keep, &mut out);
    }
    out.sort();
    out
}

/// `path` relative to `root`, written with `/`.
pub fn relative(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    Some(
        rel.components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/"),
    )
}

/// The package `file` is a source file of (design 800, CKF-1): the nearest
/// ancestor of `file`, made absolute against the current directory, that
/// holds `agl.toml`, and the file's path relative to it. `None` when no
/// ancestor holds one, or when the nearest one never reads the file
/// (CKF-5): it is not `src/**/*.agl` or `spec/**/*.agl`, or it lies under a
/// directory [`files_where`] skips.
pub fn enclosing_package(file: &Path) -> Option<(PathBuf, String)> {
    let abs = absolute(file);
    let root = abs
        .ancestors()
        .skip(1)
        .find(|d| d.join("agl.toml").is_file())?;
    let rel = relative(root, &abs)?;
    package_reads(&rel).then(|| (root.to_path_buf(), rel))
}

/// Whether a package reads its file at package-relative `rel`: a source
/// path none of whose directories [`files_where`] skips.
pub fn package_reads(rel: &str) -> bool {
    let mut dirs: Vec<&str> = rel.split('/').collect();
    dirs.pop();
    agl_check::is_source_path(rel) && !dirs.into_iter().any(skipped_dir)
}

/// Whether [`files_where`] skips the directory called `name`: a hidden one
/// or `target`.
pub fn skipped_dir(name: &str) -> bool {
    name.starts_with('.') || name == "target"
}

/// `path` made absolute against the current directory, with `.` and `..`
/// resolved by its text, not through the file system.
pub fn absolute(path: &Path) -> PathBuf {
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut out = PathBuf::new();
    for c in abs.components() {
        match c {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// The segments of the `module` line of `parsed`, a whole-file parse of
/// `text`, and the span of the first segment. `None` when the file has no
/// such line or a syntax error comes before its end (CKF-2).
pub fn module_line(parsed: &Parsed, text: &str) -> Option<(Vec<String>, Span)> {
    let tree = &parsed.tree;
    let node_of = |n: u32, kind: SyntaxKind| {
        tree.children_past_lead(n).iter().find_map(|c| match c {
            Child::Node(m) if tree.kind(*m) == Some(kind) => Some(*m),
            _ => None,
        })
    };
    let decl = node_of(tree.root()?, SyntaxKind::ModuleDecl)?;
    let path = node_of(decl, SyntaxKind::ModPath)?;
    let end = tree.node(path)?.span.end;
    if parsed.diagnostics.iter().any(|d| d.span.start < end) {
        return None;
    }
    let mut segments = Vec::new();
    let mut first = None;
    for c in tree.children(path) {
        let Child::Token(t) = c else { return None };
        let tok = parsed.tokens.get(*t as usize)?;
        match tok.kind {
            TokenKind::Lower | TokenKind::Upper => {
                segments.push(text.get(tok.span.range())?.to_string());
                first.get_or_insert(tok.span);
            }
            TokenKind::Punct(Punct::Dot)
            | TokenKind::Newline
            | TokenKind::Comment
            | TokenKind::DocComment => {}
            _ => return None,
        }
    }
    Some((segments, first?))
}

/// Where a file named `name`, checked alone, goes in its package of one
/// module (CKF-2): the package name and the file's package-relative path.
/// `module a` puts it at `src/<name>` of package `a`, `module a.b.c` at
/// `src/b/c/<name>`, and `module a.spec.x` at `spec/x/<name>`, so the
/// `module` line always matches. `None` when `segments` is empty.
pub fn lone_place(segments: &[String], name: &str) -> Option<(String, String)> {
    let (package, rest) = segments.split_first()?;
    let (top, dirs) = match rest.split_first() {
        Some((spec, dirs)) if spec == "spec" => ("spec", dirs),
        _ => ("src", rest),
    };
    let rel = std::iter::once(top)
        .chain(dirs.iter().map(String::as_str))
        .chain(std::iter::once(name))
        .collect::<Vec<_>>()
        .join("/");
    Some((package.clone(), rel))
}

/// Writes `text` to a temporary file beside `path`, then renames it over
/// `path`, so an interrupted write never leaves a truncated file. A
/// symlink is written through: its target is the file replaced (FMT-S).
pub fn replace_file(path: &Path, text: &str) -> std::io::Result<()> {
    let path = &std::fs::canonicalize(path)?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = path.with_file_name(format!(".{name}.agl-fmt.tmp"));
    let result = std::fs::write(&tmp, text)
        .and_then(|()| match std::fs::metadata(path) {
            Ok(meta) => std::fs::set_permissions(&tmp, meta.permissions()),
            Err(_) => Ok(()),
        })
        .and_then(|()| std::fs::rename(&tmp, path));
    if result.is_err() {
        // Best effort: the error to report is the one already in `result`.
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// The backend options for a program checked under `limits`: its `calls`
/// limit, stack and the heap limit tasks are charged against (BK-6,
/// BK-11, TK-13a), a real `Io` build.
pub fn options(limits: agl_interp::Limits) -> agl_llvm::Options {
    agl_llvm::Options {
        calls: limits.calls,
        stack_bytes: limits.stack,
        heap_bytes: limits.heap,
        naive_counts: false,
        simulate: None,
        tests: false,
        split_from: agl_llvm::SPLIT_FROM,
    }
}

/// The module of `prog`'s test executable (design 866, BK-101): its
/// non-integration tests as roots, one run a process, picked by index in
/// `prog.tests`' order without the integration tests. No `main` needed;
/// no command calls it, only the compiled test suite. `Err` as [`link`].
pub fn emit_tests(prog: &agl_ir::Program, opts: agl_llvm::Options) -> Result<String, String> {
    let opts = agl_llvm::Options {
        tests: true,
        ..opts
    };
    agl_llvm::emit(prog, opts).map_err(|e| e.text(prog))
}

const NO_MAIN: &str = "agl: no `pub fn main` in the root module";

/// The module of `prog`'s executable. `Err` as [`link_at`].
pub fn emit(prog: &agl_ir::Program, opts: agl_llvm::Options) -> Result<String, String> {
    if prog.main.is_none() {
        return Err(NO_MAIN.into());
    }
    agl_llvm::emit(prog, opts).map_err(|e| e.text(prog))
}

/// Links the emitted module `ll` into the executable `out`, optimised at
/// `level`. `Err` as [`link_at`].
pub fn link_module(ll: &str, out: &Path, level: Level) -> Result<(), String> {
    link_units(&[ll.to_string()], out, level)
}

fn link_units(units: &[String], out: &Path, level: Level) -> Result<(), String> {
    crate::build::link(units, out, level).map_err(|why| format!("agl: internal error: {why}"))
}

/// [`link_at`] the level of a plain `agl build`.
pub fn link(prog: &agl_ir::Program, out: &Path, opts: agl_llvm::Options) -> Result<(), String> {
    link_at(prog, out, opts, Level::Plain)
}

/// Emits `prog` under `opts` and links it into the executable `out`,
/// optimised at `level` (design 707). `Err` is the one line `agl build`
/// prints, exit 2: no `main`, a construct the backend does not compile, or
/// a failed link.
pub fn link_at(
    prog: &agl_ir::Program,
    out: &Path,
    opts: agl_llvm::Options,
    level: Level,
) -> Result<(), String> {
    if prog.main.is_none() {
        return Err(NO_MAIN.into());
    }
    let units = agl_llvm::emit_units(prog, opts).map_err(|e| e.text(prog))?;
    link_units(&units, out, level)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str) -> Option<(Vec<String>, std::ops::Range<usize>)> {
        module_line(&agl_syntax::parse_file(text), text).map(|(s, sp)| (s, sp.range()))
    }

    fn place(module: &str, name: &str) -> Option<(String, String)> {
        let segments: Vec<String> = module.split('.').map(str::to_string).collect();
        lone_place(&segments, name)
    }

    #[test]
    fn the_module_line_gives_its_segments_and_first_segment() {
        let want = vec!["app".to_string(), "a".to_string(), "b".to_string()];
        assert_eq!(
            line("module app.a.b\n\nfn f() -> Int { 1 }\n"),
            Some((want, 7..10))
        );
        let after = "module app\n\nfn f(a: Int) -> Int {\n  a +\n";
        assert_eq!(line(after).map(|l| l.0), Some(vec!["app".to_string()]));
    }

    #[test]
    fn no_module_line_or_an_error_before_its_end_reads_none() {
        assert_eq!(line("fn f() -> Int { 1 }\n"), None);
        assert_eq!(line(""), None);
        assert_eq!(line("module\n"), None);
        assert_eq!(line("@ module app\n"), None);
    }

    #[test]
    fn a_lone_file_goes_where_its_module_line_says() {
        let p = |pkg: &str, rel: &str| Some((pkg.to_string(), rel.to_string()));
        assert_eq!(place("app", "m.agl"), p("app", "src/m.agl"));
        assert_eq!(place("app.b.c", "x.agl"), p("app", "src/b/c/x.agl"));
        assert_eq!(place("app.spec", "t.spec.agl"), p("app", "spec/t.spec.agl"));
        assert_eq!(
            place("app.spec.x", "t.spec.agl"),
            p("app", "spec/x/t.spec.agl")
        );
        assert_eq!(lone_place(&[], "m.agl"), None);
    }

    #[test]
    fn a_package_reads_only_source_files_outside_skipped_directories() {
        assert!(package_reads("src/main.agl"));
        assert!(package_reads("spec/a/t.spec.agl"));
        assert!(!package_reads("examples/e.agl"));
        assert!(!package_reads("src/notes.txt"));
        assert!(!package_reads("src/.hidden/a.agl"));
        assert!(!package_reads("src/target/a.agl"));
    }

    #[test]
    fn the_nearest_package_holds_a_file_it_reads() {
        let d = std::env::temp_dir().join(format!("agl-enclosing-{}", std::process::id()));
        let inner = d.join("lib");
        std::fs::create_dir_all(inner.join("src")).unwrap();
        std::fs::create_dir_all(d.join("src")).unwrap();
        std::fs::write(d.join("agl.toml"), "").unwrap();
        std::fs::write(inner.join("agl.toml"), "").unwrap();
        let got = enclosing_package(&d.join("src").join("..").join("src").join("main.agl"));
        assert_eq!(got, Some((absolute(&d), "src/main.agl".to_string())));
        let got = enclosing_package(&inner.join("src").join("a.agl"));
        assert_eq!(got, Some((absolute(&inner), "src/a.agl".to_string())));
        assert_eq!(
            enclosing_package(&inner.join("examples").join("e.agl")),
            None
        );
        let _ = std::fs::remove_dir_all(&d);
    }
}
