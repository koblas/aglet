//! Linking for `agl build` (design 707, BK-2): the emitted module and the
//! runtime are written to a fresh private temporary directory, clang
//! links them there, and the executable is copied to its place. The
//! directory is removed whatever happens.
//!
//! A module in several units is compiled first, unit by unit, and then
//! linked (design 1074). An object is kept
//! in the user's cache directory ([`crate::cache::Objects`]) under a digest
//! of all that went into it.

use crate::cache::{Objects, digest};
use std::collections::hash_map::RandomState;
use std::fs::{self, DirBuilder, OpenOptions};
use std::hash::{BuildHasher, Hasher};
use std::io::{ErrorKind, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

/// The clang `agl build` runs: `$AGL_CLANG`, else `clang`.
fn clang() -> String {
    std::env::var("AGL_CLANG").unwrap_or_else(|_| "clang".into())
}

/// How a program is linked: how far clang optimises it, and whether its runtime
/// checks its counts (BK-140, MS-10). The emitted module does not name the
/// level.
#[derive(Clone, Copy, Debug)]
pub enum Level {
    /// `agl build`, and the tests' executable.
    Plain,
    /// `agl build --release`.
    Release,
}

impl Level {
    /// clang's flag for the level (BK-118, BK-140).
    fn flag(self) -> &'static str {
        match self {
            Level::Plain => "-O1",
            Level::Release => "-O2",
        }
    }

    /// The options of LLVM's own that clang passes on for the level. A clang
    /// need not know them.
    fn llvm_options(self) -> &'static [&'static str] {
        match self {
            Level::Plain => &[],
            Level::Release => &[NO_JUMP_THREADING, ALIGN_FUNCTIONS],
        }
    }

    /// The runtime a program of the level gets.
    fn runtime(self) -> &'static [u8] {
        match self {
            Level::Plain => agl_llvm::RUNTIME,
            Level::Release => agl_llvm::RUNTIME_RELEASE,
        }
    }
}

/// Turns jump threading off, which copies code to skip a branch it has
/// decided already. On x86-64 it made `nbody` 19% slower and `strings` 10%
/// (BK-140).
const NO_JUMP_THREADING: &str = "-jump-threading-threshold=0";

/// Starts each function at a multiple of 2^6 bytes, a cache line, as those of
/// a release's runtime do (`agl-llvm/runtime.rs`). Where a loop or a call lies
/// in its line then depends on its own function alone. Without it, two more
/// functions in the runtime moved a program that calls neither, and `fib` ran
/// 19% slower on x86-64 (BK-143).
const ALIGN_FUNCTIONS: &str = "-align-all-functions=6";

/// Links the LLVM module that `units` hold with the runtime of `level` into the
/// executable `out`, optimised as it says. Nothing is written at `out`, nor its
/// directory made, unless clang succeeds. `Err` says why, for `agl: internal
/// error: …`.
pub(crate) fn link(units: &[String], out: &Path, level: Level) -> Result<(), String> {
    let dir = TempDir::new()?;
    let clang = Clang::new(level);
    let runtime = dir.0.join("libagl_rt.a");
    write_new(&runtime, level.runtime())?;
    let exe = dir.0.join("prog");
    match units {
        // In one call, as a wrapper named by `$AGL_CLANG` may expect.
        [ll] => {
            let path = dir.0.join("prog.ll");
            write_new(&path, ll.as_bytes())?;
            clang.run(|cmd| {
                link_command(cmd.arg("-w"), std::slice::from_ref(&path), &runtime, &exe)
            })?;
        }
        _ => {
            let objects = Objects::open();
            let link = |objects: &[PathBuf]| {
                let mut cmd = Command::new(&clang.path);
                said(clang.spawn(link_command(&mut cmd, objects, &runtime, &exe))?)
            };
            let (made, reused) = clang.compile(&dir.0, units, objects.as_ref(), true)?;
            if let Err(why) = link(&made) {
                // A kept object may be damaged: all are made anew.
                if !reused {
                    return Err(why);
                }
                let again = dir.0.join("again");
                fs::create_dir(&again).map_err(|e| format!("{}: {e}", again.display()))?;
                link(&clang.compile(&again, units, objects.as_ref(), false)?.0)?;
            }
        }
    }
    if let Some(parent) = out.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    fs::copy(&exe, out).map_err(|e| format!("{}: {e}", out.display()))?;
    Ok(())
}

/// Has `cmd` link `inputs` with `runtime` into `exe`.
fn link_command<'a>(
    cmd: &'a mut Command,
    inputs: &[PathBuf],
    runtime: &Path,
    exe: &Path,
) -> &'a mut Command {
    cmd.args(inputs)
        .arg(runtime)
        .args(["-lpthread", "-lm", "-o"])
        .arg(exe)
}

/// What a clang that ran has to say if it failed.
fn said(output: Output) -> Result<(), String> {
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    Err(format!("clang failed:\n{stderr}"))
}

/// The clang of a build, and how it is called.
struct Clang {
    path: String,
    level: Level,
    /// The options of [`Level::llvm_options`] that it has not refused.
    options: Mutex<Vec<&'static str>>,
}

impl Clang {
    fn new(level: Level) -> Self {
        Clang {
            path: clang(),
            level,
            options: Mutex::new(level.llvm_options().to_vec()),
        }
    }

    fn spawn(&self, cmd: &mut Command) -> Result<Output, String> {
        (cmd.output()).map_err(|e| format!("cannot run `{}`: {e}", self.path))
    }

    fn options(&self) -> std::sync::MutexGuard<'_, Vec<&'static str>> {
        (self.options.lock()).unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Runs clang at the build's level with what `args` adds. A clang that
    /// does not know an option names it when it refuses. It is run again
    /// without those it named, and keeps the others.
    fn run(&self, args: impl Fn(&mut Command) -> &mut Command) -> Result<(), String> {
        loop {
            let options = self.options().clone();
            let mut cmd = Command::new(&self.path);
            cmd.arg(self.level.flag())
                .args(options.iter().flat_map(|o| ["-mllvm", o]));
            let output = self.spawn(args(&mut cmd))?;
            if output.status.success() {
                return Ok(());
            }
            let stderr = String::from_utf8_lossy(&output.stderr);
            if !options.iter().any(|o| stderr.contains(o)) {
                return said(output);
            }
            self.options().retain(|o| !stderr.contains(o));
        }
    }

    /// Compiles each of `units` to an object, in `dir` or among those `kept`
    /// if it may `reuse` them, as many at a time as there are cores. Gives them in order, and whether
    /// one was there already.
    fn compile(
        &self,
        dir: &Path,
        units: &[String],
        kept: Option<&Objects>,
        reuse: bool,
    ) -> Result<(Vec<PathBuf>, bool), String> {
        // Without knowing which clang it is, nothing it made is found again.
        let kept = kept.and_then(|k| Some((k, self.identity()?)));
        let mut found = Vec::new();
        let mut todo = Vec::new();
        for (i, ll) in units.iter().enumerate() {
            let place = (kept.as_ref())
                .map(|(k, clang)| (k, k.place(digest(&[clang.as_bytes(), ll.as_bytes()]))));
            match place {
                Some((k, at)) if reuse && k.has(&at) => found.push(at),
                place => {
                    let object = dir.join(format!("{i}.o"));
                    found.push(object.clone());
                    todo.push((ll, dir.join(format!("{i}.ll")), object, place));
                }
            }
        }
        // The longest first, so that none is left to run alone.
        todo.sort_by_key(|(ll, ..)| std::cmp::Reverse(ll.len()));
        let next = AtomicUsize::new(0);
        let failed = Mutex::new(None);
        let work = || {
            while let Some((ll, source, object, place)) =
                todo.get(next.fetch_add(1, Ordering::Relaxed))
            {
                let made = write_new(source, ll.as_bytes()).and_then(|()| {
                    self.run(|cmd| cmd.args(["-w", "-c"]).arg(source).arg("-o").arg(object))
                });
                match (made, place) {
                    (Ok(()), Some((k, at))) => k.keep(object, at),
                    (Ok(()), None) => {}
                    (Err(why), _) => {
                        next.store(todo.len(), Ordering::Relaxed);
                        (failed.lock())
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .get_or_insert(why);
                    }
                }
            }
        };
        let cores = std::thread::available_parallelism().map_or(1, usize::from);
        std::thread::scope(|s| {
            for _ in 1..cores.min(todo.len()) {
                // With fewer threads than cores the others do its work.
                let _ = std::thread::Builder::new().spawn_scoped(s, work);
            }
            work();
        });
        if let Some((k, _)) = &kept
            && !todo.is_empty()
        {
            k.prune();
        }
        match (failed.into_inner()).unwrap_or_else(std::sync::PoisonError::into_inner) {
            Some(why) => Err(why),
            None => Ok((found, todo.len() < units.len())),
        }
    }

    /// Everything but a unit's text that decides what clang makes of it: the
    /// program, as it describes itself and as its file is, how it is called,
    /// and the variables it reads.
    fn identity(&self) -> Option<String> {
        let version = Command::new(&self.path).arg("--version").output().ok()?;
        // A name with a `/` is a path, and any other is looked up.
        let path = std::env::var_os("PATH").unwrap_or_default();
        let file = if self.path.contains('/') {
            Some(PathBuf::from(&self.path))
        } else {
            std::env::split_paths(&path)
                .map(|dir| dir.join(&self.path))
                .find(|p| p.is_file())
        };
        let file = file.and_then(|p| p.canonicalize().ok());
        let meta = file.as_ref().and_then(|p| p.metadata().ok());
        let mut variables: Vec<_> = std::env::vars_os()
            .filter(|(name, _)| {
                let name = name.to_string_lossy();
                READ_BY_CLANG.contains(&&*name) || name.starts_with("NIX_")
            })
            .collect();
        variables.sort();
        version.status.success().then(|| {
            format!(
                "{:?}",
                (
                    version.stdout,
                    file,
                    meta.map(|m| (m.len(), m.modified().ok())),
                    self.level.flag(),
                    self.level.llvm_options(),
                    variables,
                )
            )
        })
    }
}

/// The variables besides those of Nix's wrapper that change what clang makes
/// of a module.
const READ_BY_CLANG: [&str; 5] = [
    "SDKROOT",
    "DEVELOPER_DIR",
    "MACOSX_DEPLOYMENT_TARGET",
    "CCC_OVERRIDE_OPTIONS",
    "COMPILER_PATH",
];

/// Writes `bytes` to a file `path` that must not exist yet, so a link
/// planted there is not followed.
fn write_new(path: &Path, bytes: &[u8]) -> Result<(), String> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .and_then(|mut f| f.write_all(bytes))
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// A directory only this process made, removed on drop.
struct TempDir(PathBuf);

impl TempDir {
    /// A new directory under the system's temporary one, its name ending
    /// in a random suffix; created exclusively, owner-only on Unix.
    fn new() -> Result<TempDir, String> {
        let base = std::env::temp_dir();
        let mut last = None;
        for _ in 0..16 {
            let suffix = RandomState::new().build_hasher().finish();
            let path = base.join(format!("agl-build-{}-{suffix:016x}", std::process::id()));
            let mut builder = DirBuilder::new();
            #[cfg(unix)]
            std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
            match builder.create(&path) {
                Ok(()) => return Ok(TempDir(path)),
                Err(e) if e.kind() == ErrorKind::AlreadyExists => last = Some(e),
                Err(e) => {
                    return Err(format!(
                        "cannot create a directory in {}: {e}",
                        base.display()
                    ));
                }
            }
        }
        Err(format!(
            "cannot create a directory in {}: {}",
            base.display(),
            last.map_or_else(String::new, |e| e.to_string())
        ))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
