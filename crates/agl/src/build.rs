//! Linking for `agl build` (design 707, BK-2): the emitted module and the
//! runtime are written to a fresh private temporary directory, clang
//! links them there, and the executable is copied to its place. The
//! directory is removed whatever happens.

use std::collections::hash_map::RandomState;
use std::fs::{self, DirBuilder, OpenOptions};
use std::hash::{BuildHasher, Hasher};
use std::io::{ErrorKind, Write as _};
use std::path::{Path, PathBuf};
use std::process::Command;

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

/// Links LLVM module `ll` with the runtime of `level` into the executable
/// `out`, optimised as it says. Nothing is written at `out`, nor its directory made,
/// unless clang succeeds. `Err` says why, for `agl: internal error: …`.
pub(crate) fn link(ll: &str, out: &Path, level: Level) -> Result<(), String> {
    let dir = TempDir::new()?;
    link_in(&dir.0, ll, out, level)
}

fn link_in(dir: &Path, ll: &str, out: &Path, level: Level) -> Result<(), String> {
    let ll_path = dir.join("prog.ll");
    let rt_path = dir.join("libagl_rt.a");
    let exe = dir.join("prog");
    write_new(&ll_path, ll.as_bytes())?;
    write_new(&rt_path, level.runtime())?;
    let cc = clang();
    let run = |options: &[&str]| {
        Command::new(&cc)
            .arg(level.flag())
            .args(options.iter().flat_map(|o| ["-mllvm", o]))
            .arg("-w")
            .arg(&ll_path)
            .arg(&rt_path)
            .arg("-lpthread")
            .arg("-lm")
            .arg("-o")
            .arg(&exe)
            .output()
            .map_err(|e| format!("cannot run `{cc}`: {e}"))
    };
    // A clang that does not know an option names it when it refuses. It is run
    // again without those it named, and keeps the others.
    let mut options = level.llvm_options().to_vec();
    let output = loop {
        let output = run(&options)?;
        let passed = options.len();
        if !output.status.success() {
            let said = String::from_utf8_lossy(&output.stderr);
            options.retain(|o| !said.contains(o));
        }
        if options.len() == passed {
            break output;
        }
    };
    if !output.status.success() {
        return Err(format!(
            "clang failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    if let Some(parent) = out.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    fs::copy(&exe, out).map_err(|e| format!("{}: {e}", out.display()))?;
    Ok(())
}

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
