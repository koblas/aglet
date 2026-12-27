//! How `agl-rt` is compiled for a program: `build.rs` runs it for what `agl`
//! carries, and `agl/tests/counts.rs` for the runtime of an installed `agl`.

use std::path::Path;
use std::process::Command;

/// The runtime counts what each task owns, and checks it as the task ends
/// (DOC-SPEC 15, requirement 4): that of a plain `agl build`.
pub const COUNTS: &str = "agl_counts";

/// The command that compiles the runtime at `rt`, the `agl-rt` crate, to the
/// static library `out`, an absolute path, with each cfg of `cfgs` set; for
/// the host when there is no `target`. Without [`COUNTS`] it is a release's:
/// each of its functions starts a cache line, as the program's do (BK-143), and
/// it is one codegen unit, so that a change to one module does not decide what
/// is inlined in another (BK-147).
pub fn compile(rustc: &str, target: Option<&str>, rt: &Path, out: &Path, cfgs: &[&str]) -> Command {
    let mut cmd = Command::new(rustc);
    // Keep these flags in step with `runtime` in .claude/scripts/sanitize.sh.
    // From the crate's own directory, so that no path of this checkout gets
    // into the library: the same source gives the same bytes everywhere.
    cmd.current_dir(rt)
        .args(["--crate-type", "staticlib", "--crate-name", "agl_rt"])
        .args(["--edition", "2024"])
        .args(["-C", "panic=abort", "-C", "opt-level=2"]);
    if let Some(target) = target {
        cmd.args(["--target", target]);
    }
    if !cfgs.contains(&COUNTS) {
        // `ALIGN_FUNCTIONS` in crates/agl/src/build.rs.
        cmd.args(["-C", "llvm-args=-align-all-functions=6"])
            .args(["-C", "codegen-units=1"]);
    }
    for cfg in cfgs {
        cmd.args(["--cfg", cfg]);
    }
    cmd.arg("-o").arg(out).arg("src/lib.rs");
    cmd
}
