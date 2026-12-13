//! Loading a package and linking a program, shared by the `agl` binary
//! and the suites that run `main` in-process (design 715): reading the
//! package and its path dependencies (design 62), checking and lowering
//! them (decision LK-52), and linking the emitted module with the runtime
//! (design 707). Nothing here prints; each failure is returned as the
//! text `agl` would print.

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

/// The package at `root` checked and lowered with its dependencies: the
/// code runs against the lowered build, dependency code included
/// (decision LK-52). Layout is not judged (spec section 14).
pub fn load(root: &Path) -> Result<(agl_check::Report, agl_ir::Program), LoadError> {
    let manifest = root.join("agl.toml");
    if !manifest.is_file() {
        return Err(LoadError::Read(vec![format!(
            "{}: not a package (no agl.toml)",
            root.display()
        )]));
    }
    let src = read_package(root, &manifest).map_err(|e| LoadError::Read(vec![e]))?;
    let build = load_with_dependencies(root, src).map_err(LoadError::Read)?;
    let (report, program) = agl_check::build::lower_build(build);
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
fn read_dependency(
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
                if !name.starts_with('.') && name != "target" {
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

/// The backend options for a program checked under `limits`: its `calls`
/// limit and stack (BK-6, BK-11), a real `Io` build.
pub fn options(limits: agl_interp::Limits) -> agl_llvm::Options {
    agl_llvm::Options {
        calls: limits.calls,
        stack_bytes: limits.stack,
        naive_counts: false,
        simulate: None,
    }
}

/// Emits `prog` under `opts` and links it into the executable `out`
/// (design 707). `Err` is the one line `agl build` prints, exit 2: no
/// `main`, a construct the backend does not compile, or a failed link.
pub fn link(prog: &agl_ir::Program, out: &Path, opts: agl_llvm::Options) -> Result<(), String> {
    if prog.main.is_none() {
        return Err("agl: no `pub fn main` in the root module".into());
    }
    let ll = agl_llvm::emit(prog, opts).map_err(|e| e.text(prog))?;
    crate::build::link(&ll, out).map_err(|why| format!("agl: internal error: {why}"))
}
