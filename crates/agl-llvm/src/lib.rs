//! The compiled backend (DOC-SPEC 15, "Compiled backend"; design 707):
//! a lowered [`Program`] to one textual LLVM module, which `agl build`
//! links with a runtime ([`RUNTIME`]) into a native executable that prints, traps
//! and exits as `agl run` does.
//!
//! [`emit`] walks every function reachable from `main` and refuses the
//! first construct outside what it compiles ([`BuildError::NotCompiled`]).
//! The module is LLVM 18 syntax: opaque pointers, no target triple. This
//! crate neither writes files nor runs clang; the `agl` binary does.

mod emit;
mod units;

use agl_ir::{Loc, Program};
pub use units::SPLIT_FROM;

/// The `agl-rt` runtime as a static library for this target, built by
/// `build.rs`; clang links it with each module of a plain build. It checks
/// each task's counts as the task ends (DOC-SPEC 15, "Memory safety is a
/// property of the runtime", requirement 4).
pub const RUNTIME: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/plain/libagl_rt.a"));

/// [`RUNTIME`] without that check, for `agl build --release`.
pub const RUNTIME_RELEASE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/release/libagl_rt.a"));

/// What the build is told beyond the program.
#[derive(Clone, Debug)]
pub struct Options {
    /// The `calls` limit: one more traps `StackOverflow` (BK-11).
    pub calls: usize,
    /// Bytes of stack for `main` and for each task (BK-6, BK-34), rounded up
    /// to a power of two from 1 MiB to 4 GiB.
    pub stack_bytes: usize,
    /// The heap limit in bytes, which only spawned tasks are charged
    /// against (TK-13a; values are not counted, BK-24).
    pub heap_bytes: usize,
    /// Turns the ownership pass off: every place read is retained and
    /// released after its statement. Only for measuring the pass (design
    /// 714, `AGL_BUILD_NAIVE_COUNTS`).
    pub naive_counts: bool,
    /// Runs `main` under the simulated `Io` instead of the real one
    /// (design 715); no command sets it, only the `run/` suite.
    pub simulate: Option<Simulate>,
    /// Builds the test executable instead (design 866, BK-101): every
    /// non-integration test is a root, and `main` runs the one `argv[1]`
    /// names under a simulated `Io` with seed 0. No command sets it.
    pub tests: bool,
    /// The bytes of module text from which [`emit_units`] cuts it into units:
    /// [`SPLIT_FROM`], but for a test (`AGL_BUILD_SPLIT_FROM`).
    pub split_from: usize,
}

impl Options {
    /// Whether the build runs on the simulated `Io`: a simulated program
    /// build, or a test build (design 866 part 2, BK-104). Every emit-time
    /// choice between the host and the simulated world reads this.
    pub fn simulated(&self) -> bool {
        self.simulate.is_some() || self.tests
    }
}

/// The simulated `Io` a build gives `main` (design 715): its seed, and
/// the file the run writes its trace to.
#[derive(Clone, Debug)]
pub struct Simulate {
    pub seed: u64,
    pub trace: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BuildError {
    /// A construct the backend does not compile yet (BK-4): `what`, where.
    NotCompiled { what: String, loc: Option<Loc> },
}

impl BuildError {
    /// The one line `agl build` prints for it.
    pub fn text(&self, prog: &Program) -> String {
        match self {
            BuildError::NotCompiled { what, loc } => match loc {
                Some(l) => format!(
                    "agl: {}:{}:{}: {what} is not compiled yet",
                    prog.files.get(l.file as usize).map_or("?", String::as_str),
                    l.line,
                    l.col
                ),
                None => format!("agl: {what} is not compiled yet"),
            },
        }
    }
}

/// The LLVM module for `prog`, or the first construct it does not compile.
pub fn emit(prog: &Program, opts: Options) -> Result<String, BuildError> {
    emit::modules(prog, opts, usize::MAX).map(|units| units.concat())
}

/// As [`emit`], cut into units that link into the same program when the
/// module is long enough ([`Options::split_from`]; design 1074).
pub fn emit_units(prog: &Program, opts: Options) -> Result<Vec<String>, BuildError> {
    let from = opts.split_from;
    emit::modules(prog, opts, from)
}
