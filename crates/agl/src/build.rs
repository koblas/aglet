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

/// How far clang optimises a program. Nothing else differs between the two:
/// both get the same module, with every check (BK-140).
#[derive(Clone, Copy, Debug)]
pub enum Level {
    /// `agl build`, and the tests' executable.
    Plain,
    /// `agl build --release`.
    Release,
}

impl Level {
    /// clang's flags for the level (BK-118, BK-140). `-O2` alone also joins
    /// neighbouring `Float` loads and stores into wide ones, and on x86-64 a
    /// wide load just after two narrow stores waits for both: `nbody` took
    /// 25% longer than at `-O1`.
    fn flags(self) -> &'static [&'static str] {
        match self {
            Level::Plain => &["-O1"],
            Level::Release => &["-O2", "-fno-slp-vectorize"],
        }
    }
}

/// Links LLVM module `ll` with the runtime into the executable `out`,
/// optimised at `level`. Nothing is written at `out`, nor its directory made,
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
    write_new(&rt_path, agl_llvm::RUNTIME)?;
    let cc = clang();
    let output = Command::new(&cc)
        .args(level.flags())
        .arg("-w")
        .arg(&ll_path)
        .arg(&rt_path)
        .arg("-lpthread")
        .arg("-lm")
        .arg("-o")
        .arg(&exe)
        .output()
        .map_err(|e| format!("cannot run `{cc}`: {e}"))?;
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
