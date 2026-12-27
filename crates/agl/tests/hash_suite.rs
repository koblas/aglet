//! The order of a `Map` or `Set` (DOC-SPEC 13, "Order in `Map` and `Set`";
//! design 962), where one seed is not enough to show it: `agl run` and the
//! compiled build walk alike under every seed, a constant's order is the
//! same under every seed, any other order changes with it, and under the
//! real `Io` it changes from one process to the next.
//!
//! The programs are those of `conformance/run/0107`, `0110` and `0131`, which
//! `sim_suite` runs under one seed. clang (`$AGL_CLANG`, else `clang`) must
//! be present, as there.

// reason: a test harness; a failed setup step should stop the test.
#![allow(clippy::panic, clippy::expect_used, clippy::unwrap_used)]

// reason: the other suites share more of it.
#[allow(dead_code)]
mod common;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use agl::driver;

/// The seeds each program runs under.
const SEEDS: [u64; 8] = [0, 1, 2, 3, 0xFF, 1 << 32, 1 << 63, u64::MAX];

/// A directory of this suite's own for `name`'s files.
fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("hash_suite")
        .join(name);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Runs `f` on a stack as deep as the one `agl` gives lowering and the
/// evaluator.
fn deep<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(agl_interp::STACK_SIZE)
        .spawn(f)
        .unwrap()
        .join()
        .unwrap()
}

/// `cmd`'s standard output. It must end with status 0 and print nothing
/// else.
fn stdout(mut cmd: Command) -> String {
    let who = format!("{cmd:?}");
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = common::output_within(cmd, None).expect("the program ended in time");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success() && err.is_empty(), "{who}: {err}");
    String::from_utf8(out.stdout).unwrap()
}

/// What the case `conformance/run/<case>` prints under each of [`SEEDS`],
/// in the interpreter and in a simulated build, which must agree.
fn under_each_seed(case: &'static str) -> Vec<String> {
    deep(move || {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/run");
        let (report, prog) =
            driver::load(&root.join(case), driver::Checks::All).expect("the case loads");
        let dir = scratch(case);
        let mut all = Vec::new();
        for seed in SEEDS {
            let run = agl_interp::run_main_simulated(&prog, &[], report.limits, seed);
            assert_eq!(run.status, 0, "{case} under {seed}: {}", run.stderr);
            let exe = dir.join(format!("s{seed}"));
            let opts = agl_llvm::Options {
                simulate: Some(agl_llvm::Simulate {
                    seed,
                    trace: dir.join("trace.json").to_string_lossy().into_owned(),
                }),
                ..driver::options(report.limits)
            };
            driver::link(&prog, &exe, opts).expect("the case links");
            assert_eq!(
                stdout(Command::new(&exe)),
                run.stdout,
                "{case} under {seed}: the build (left) and `agl run` (right)"
            );
            all.push(run.stdout);
        }
        all
    })
}

/// How many different texts line `n` (from 0) of `outs` has.
fn texts(outs: &[String], n: usize) -> usize {
    outs.iter()
        .map(|o| o.lines().nth(n).expect("the line"))
        .collect::<BTreeSet<_>>()
        .len()
}

#[test]
fn both_back_ends_walk_alike_under_every_seed() {
    let outs = under_each_seed("0107-hash-walk-order");
    // Twelve `Int`s: 1 in 12! that two seeds agree.
    assert!(texts(&outs, 0) > 1, "the seed changes no order: {outs:?}");
    let first = outs[0].lines().collect::<Vec<_>>();
    let constant = first
        .iter()
        .position(|l| *l == "true")
        .expect("the constant's line is before the one `true`")
        - 1;
    assert_eq!(texts(&outs, constant), 1, "a constant's order: {outs:?}");
    // A changed copy of it has nine items in the program's own order.
    assert!(texts(&outs, constant + 2) > 1, "a changed copy: {outs:?}");
}

#[test]
fn both_back_ends_walk_keys_of_std_alike_under_every_seed() {
    let outs = under_each_seed("0110-hash-walk-std-keys");
    assert!(outs.iter().collect::<BTreeSet<_>>().len() > 1, "{outs:?}");
}

#[test]
fn both_back_ends_pop_alike_under_every_seed() {
    let outs = under_each_seed("0131-pop-order-shared");
    // Twelve `Int`s, and a constant's after its first pop took the seed.
    assert!(texts(&outs, 0) > 1, "the seed changes no order: {outs:?}");
    assert!(texts(&outs, 3) > 1, "a constant's pops: {outs:?}");
}

/// Prints a constant's items, then those of a set it makes, both of 40
/// items: 1 in 40! that two runs agree on the second by chance.
const REAL: &str = "module app

import std.string

let fixed: Set<Int> = Seq.range(from: 0, to: 40).to_set()

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(string.debug(fixed.to_list()))?
  io.console.print(string.debug(Seq.range(from: 0, to: 40).to_set().to_list()))?
  return Ok(())
}
";

#[test]
fn the_order_changes_from_process_to_process() {
    let dir = scratch("real");
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("agl.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2027\"\n",
    )
    .unwrap();
    std::fs::write(dir.join("src/main.agl"), REAL).unwrap();
    let exe = dir.join("built");
    {
        let (dir, exe) = (dir.clone(), exe.clone());
        deep(move || {
            let (report, prog) =
                driver::load(&dir, driver::Checks::All).expect("the program loads");
            driver::link(&prog, &exe, driver::options(report.limits)).expect("it links");
        });
    }
    let run = || {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_agl"));
        cmd.arg("run").current_dir(&dir);
        cmd
    };
    let outs = [
        stdout(run()),
        stdout(run()),
        stdout(Command::new(&exe)),
        stdout(Command::new(&exe)),
    ];
    assert_eq!(texts(&outs, 0), 1, "a constant's order: {outs:?}");
    assert_eq!(texts(&outs, 1), outs.len(), "{outs:?}");
}
