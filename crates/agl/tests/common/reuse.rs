//! What a built program printed the last time, so that a native suite can
//! compare it again without linking and running it.
//!
//! A run is found by all that decides it: the emitted module, the runtime
//! linked in, clang and its flags, and what the harness gives the program.
//! What it should print is no part of that. The suite compares a run it
//! finds here as it compares a new one, so a changed interpreter or expected
//! file still fails.
//!
//! Off unless `AGL_TEST_REUSE` names a directory, which `verify.sh` does and
//! CI does not: CI builds and runs every case. Off too with `AGL_CLANG`,
//! whose program may be a wrapper that changes what is linked.
//! `AGL_TEST_REUSE_LOG` names a file that gets a line for each case.

use std::ffi::OsString;
use std::hash::Hasher;
use std::io::Write;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Output};
use std::sync::OnceLock;
use std::time::SystemTime;

/// The parts of a run, in an order its suite chooses. `None` is a file the
/// program did not write.
pub type Run = Vec<Option<Vec<u8>>>;

/// Where runs are kept, if they are.
#[derive(Clone)]
pub struct Store {
    dir: Option<PathBuf>,
    log: Option<PathBuf>,
}

impl Store {
    /// The one the environment names.
    pub fn from_env() -> Store {
        let var = |name: &str| std::env::var_os(name);
        Store {
            dir: dir(&var),
            log: var("AGL_TEST_REUSE_LOG").map(Into::into),
        }
    }

    /// An empty one at `dir`, with its log, for a test of a suite.
    pub fn empty(dir: &Path) -> Store {
        let _ = std::fs::remove_dir_all(dir);
        std::fs::create_dir_all(dir).expect("make the directory of runs");
        Store {
            dir: Some(dir.into()),
            log: Some(dir.join("log")),
        }
    }

    /// What the log says, a word for each case.
    pub fn log(&self) -> Vec<String> {
        let text = self.log.as_ref().map(std::fs::read_to_string);
        let text = text.and_then(Result::ok).unwrap_or_default();
        text.lines().map(str::to_string).collect()
    }

    /// The run that `parts` decide, beside the runtime, clang and the
    /// harness. Give the module's text, the suite's own source, and each
    /// argument.
    pub fn kept(&self, parts: &[&[u8]]) -> Kept {
        let at = self.dir.as_ref().map(|dir| {
            static TOOLS: OnceLock<String> = OnceLock::new();
            let tools = TOOLS.get_or_init(tools);
            let mut all = vec![tools.as_bytes()];
            all.extend(parts);
            dir.join(format!("{}.run", name(&all)))
        });
        let log = at.as_ref().and(self.log.clone());
        Kept { at, log }
    }
}

/// Where one run is kept, if runs are.
pub struct Kept {
    at: Option<PathBuf>,
    log: Option<PathBuf>,
}

/// The directory of runs, given the environment.
pub fn dir(var: &dyn Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    if var("AGL_CLANG").is_some() {
        return None;
    }
    var("AGL_TEST_REUSE")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
}

/// A name for `parts`: 128 bits, each part's length counted in, so that no
/// two lists of parts run together.
pub fn name(parts: &[&[u8]]) -> String {
    let half = |salt: u8| {
        // `DefaultHasher::new` has fixed keys, so every process agrees.
        let mut h = std::hash::DefaultHasher::new();
        h.write_u8(salt);
        for p in parts {
            h.write_usize(p.len());
            h.write(p);
        }
        h.finish()
    };
    format!("{:016x}{:016x}", half(0), half(1))
}

/// A name for what is the same for every case of a process: the runtime,
/// clang, and the code that links a program and runs it.
fn tools() -> String {
    let version = Command::new("clang")
        .arg("--version")
        .output()
        .expect("run clang");
    // A wrapper's version is that of the clang it wraps: where it is differs.
    let clang = std::env::var_os("PATH")
        .iter()
        .flat_map(std::env::split_paths)
        .map(|d| d.join("clang"))
        .find(|p| p.is_file())
        .and_then(|p| p.canonicalize().ok())
        .unwrap_or_default();
    let system = Command::new("uname").arg("-sr").output();
    let system = system.expect("run uname").stdout;
    // What nixpkgs' wrapper and clang itself read beside their arguments.
    let flags = [
        "NIX_CFLAGS_COMPILE",
        "NIX_LDFLAGS",
        "NIX_HARDENING_ENABLE",
        "MACOSX_DEPLOYMENT_TARGET",
        "SDKROOT",
    ]
    .map(|v| std::env::var_os(v).unwrap_or_default());
    let mut all: Vec<&[u8]> = flags.iter().map(|f| f.as_encoded_bytes()).collect();
    all.extend([
        agl_llvm::RUNTIME,
        &system,
        &version.stdout,
        clang.as_os_str().as_encoded_bytes(),
        include_bytes!("../../src/build.rs"),
        include_bytes!("../../src/driver.rs"),
        include_bytes!("mod.rs"),
        include_bytes!("reuse.rs"),
    ]);
    name(&all)
}

impl Kept {
    /// The run, if it was kept whole and has `parts` parts.
    pub fn read(&self, parts: usize) -> Option<Run> {
        let at = self.at.as_ref()?;
        let run = std::fs::read(at)
            .ok()
            .and_then(|bytes| decode(&bytes))
            .filter(|run| run.len() == parts);
        if run.is_some() {
            // `verify.sh` removes the runs that nothing has read lately.
            let _ = std::fs::File::options()
                .append(true)
                .open(at)
                .and_then(|f| f.set_modified(SystemTime::now()));
        }
        self.note(if run.is_some() { "reused" } else { "built" });
        run
    }

    /// Keeps `run`. Only for one that passed: a failure must run again.
    pub fn keep(&self, run: &Run) {
        let Some(at) = &self.at else { return };
        // Whole or not at all, as another gate may be reading. The next run
        // does the work again if this fails.
        let tmp = at.with_extension(format!("{}.tmp", std::process::id()));
        if std::fs::write(&tmp, encode(run))
            .and_then(|()| std::fs::rename(&tmp, at))
            .is_err()
        {
            let _ = std::fs::remove_file(&tmp);
        }
    }

    /// Forgets the run, one that was read and then failed: the case is to be
    /// built again, so that no failure rests on what was kept.
    pub fn forget(&self) {
        if let Some(at) = &self.at {
            let _ = std::fs::remove_file(at);
        }
    }

    fn note(&self, what: &str) {
        let Some(log) = &self.log else { return };
        let file = std::fs::File::options().append(true).create(true).open(log);
        // One write a line: other processes append too.
        let _ = file.and_then(|mut f| f.write_all(format!("{what}\n").as_bytes()));
    }
}

/// `out` as three parts of a run.
pub fn parts(out: &Output) -> [Option<Vec<u8>>; 3] {
    [
        Some(out.status.into_raw().to_le_bytes().to_vec()),
        Some(out.stdout.clone()),
        Some(out.stderr.clone()),
    ]
}

/// The output that [`parts`] took apart.
pub fn output(parts: &[Option<Vec<u8>>]) -> Option<Output> {
    let [Some(status), Some(stdout), Some(stderr)] = parts else {
        return None;
    };
    let status = i32::from_le_bytes(status.as_slice().try_into().ok()?);
    Some(Output {
        status: ExitStatus::from_raw(status),
        stdout: stdout.clone(),
        stderr: stderr.clone(),
    })
}

/// The length that stands for a part which is `None`.
const ABSENT: u64 = u64::MAX;

fn encode(run: &Run) -> Vec<u8> {
    let mut out = (run.len() as u64).to_le_bytes().to_vec();
    for part in run {
        let len = part.as_ref().map_or(ABSENT, |p| p.len() as u64);
        out.extend(len.to_le_bytes());
        out.extend(part.iter().flatten());
    }
    out
}

/// The run in `bytes`, or `None` if they are cut short or run on.
fn decode(mut bytes: &[u8]) -> Option<Run> {
    fn number(bytes: &mut &[u8]) -> Option<u64> {
        let (n, rest) = bytes.split_first_chunk::<8>()?;
        *bytes = rest;
        Some(u64::from_le_bytes(*n))
    }
    let mut run = Vec::new();
    for _ in 0..number(&mut bytes)? {
        run.push(match number(&mut bytes)? {
            ABSENT => None,
            len => {
                let (part, rest) = bytes.split_at_checked(usize::try_from(len).ok()?)?;
                bytes = rest;
                Some(part.to_vec())
            }
        });
    }
    bytes.is_empty().then_some(run)
}
