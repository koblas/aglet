//! Generated programs (DOC-SPEC 15, "Memory safety is a property of the
//! runtime", requirement 3; design 940, PR 5). Each seed makes a program
//! that builds, shares, changes and sends values, and runs it in the
//! interpreter, in the one that always copies and compiled. Some also run
//! compiled for the real `Io`, on as many workers as the machine has cores. Any
//! difference, wrong count or sanitizer report fails, and the program is shrunk.
//!
//! `AGL_GEN_SEEDS` picks the seeds: `N` for one, `FROM..TO` for a range,
//! `full` for the fixed set.
//!
//! The always-copy mode is only in a debug build of the interpreter, so
//! there is nothing to run under `cargo test --release`.

// reason: a test harness; a failed setup step should stop the test.
#![allow(clippy::panic, clippy::expect_used, clippy::unwrap_used)]
#![cfg(debug_assertions)]

// reason: the other suites share more of it.
#[allow(dead_code)]
#[path = "../common/mod.rs"]
mod common;
mod ops;
mod render;
mod rng;
mod run;
mod shrink;
mod table;
mod tasks;
mod ty;

use ops::Program;
use run::{Found, Runner};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Output};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

/// The seeds of a plain `cargo test`: about ten seconds.
const FEW: Range<u64> = 0..24;

/// The fixed set, which `sanitize.sh` and CI run: every operation, call and
/// type is in it, and it catches each fault that `sanitize.sh` plants.
const FULL: Range<u64> = 0..600;

/// `N`, `FROM..TO` or `full`.
const SEEDS: &str = "AGL_GEN_SEEDS";

/// How a program must fail, for a build or a runtime with a fault: some
/// seed must, and no other failure counts.
const WANT: &str = "AGL_GEN_WANT";

/// The command that runs seed `{}` again, if it is not `cargo test`.
const REPEAT: &str = "AGL_GEN_REPEAT";

/// How many failures are shrunk and shown.
const SHOWN: usize = 3;

/// The child of the suite that always copies: no test of its own.
#[test]
#[ignore = "run by gen_suite"]
fn copier() {
    if std::env::var_os(run::COPIER).is_some() {
        run::copies();
    }
}

#[test]
fn gen_suite() {
    let seeds = std::env::var(SEEDS).map_or(FEW, |s| range(&s));
    let ran = seeds.end - seeds.start;
    if ran == 1 {
        println!("{}", render::source(&Program::new(seeds.start)));
    }
    let dir =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("gen_suite-{}", std::process::id()));
    let want = std::env::var(WANT).ok();
    let Ran {
        failures,
        seen,
        copies,
    } = run_all(seeds.clone(), &dir, want.as_deref());
    if let Some(want) = want {
        let _ = std::fs::remove_dir_all(&dir);
        let found = failures.iter().find(|(_, found)| found.key == want);
        let (seed, _) = found.unwrap_or_else(|| panic!("no program failed so: {want}"));
        println!("gen_suite: seed {seed} failed as it should: {want}");
        return;
    }
    println!("gen_suite: {ran} programs, {} failed", failures.len());
    let mut shown: Vec<&str> = Vec::new();
    let mut text = String::new();
    for (seed, found) in &failures {
        if shown.len() < SHOWN && !shown.contains(&found.key.as_str()) {
            shown.push(&found.key);
            text += &explained(&dir, *seed, found);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    let all: Vec<String> = failures
        .iter()
        .map(|(seed, found)| format!("{seed} ({})", found.key))
        .collect();
    assert!(
        all.is_empty(),
        "{} of {ran} generated programs failed: {}\n{text}",
        all.len(),
        all.join(", ")
    );
    assert!(
        ran == 1 || copies > 0,
        "the interpreter that always copies made no copy"
    );
    if seeds == FULL {
        let wanted = ops::wanted().into_iter();
        let never: Vec<String> = wanted.filter(|tag| !seen.contains(tag)).collect();
        assert!(never.is_empty(), "no program ran: {}", never.join(", "));
    }
}

/// What the programs of some seeds came to.
#[derive(Default)]
struct Ran {
    /// By seed.
    failures: BTreeMap<u64, Found>,
    /// What the others printed that they ran.
    seen: BTreeSet<String>,
    /// How many copies the interpreter that always copies made.
    copies: usize,
}

/// Runs the programs of `seeds`, some at once, with their files under
/// `dir`. Stops at a failure whose key is `want`.
fn run_all(seeds: Range<u64>, dir: &Path, want: Option<&str>) -> Ran {
    let next = AtomicU64::new(seeds.start);
    let ran: Mutex<Ran> = Mutex::default();
    let work = |worker: usize| {
        let mut runner = Runner::new(dir.join(worker.to_string()));
        loop {
            let seed = next.fetch_add(1, Ordering::Relaxed);
            if seed >= seeds.end {
                ran.lock().unwrap().copies += runner.copies;
                return;
            }
            let name = format!("g{seed}");
            let program = run::step(&name, "write", || Program::new(seed));
            match tried(&mut runner, &name, &program, seed) {
                Ok(stdout) => ran.lock().unwrap().seen.extend(ops::seen(&stdout)),
                Err(found) => {
                    if want == Some(found.key.as_str()) {
                        next.store(seeds.end, Ordering::Relaxed);
                    }
                    ran.lock().unwrap().failures.insert(seed, found);
                }
            }
        }
    };
    std::thread::scope(|s| {
        for worker in 0..workers() {
            let work = &work;
            s.spawn(move || work(worker));
        }
    });
    ran.into_inner().unwrap()
}

/// Runs `program` as `name` under `seed`, and one in six on several workers. Of
/// another sixth it runs what prints the same however many there are, with calls
/// of `par_map` that share their items out.
fn tried(runner: &mut Runner, name: &str, program: &Program, seed: u64) -> Result<String, Found> {
    let source = render::source(program);
    let stdout = runner.run(name, &source, seed)?;
    if run::several_workers() {
        match seed % 6 {
            0 => runner.on_the_host(name, &source, seed, false)?,
            3 => runner.on_the_host(name, &render::source(&program.shared_out()), seed, true)?,
            _ => {}
        }
    }
    Ok(stdout)
}

/// The seeds `text` names.
fn range(text: &str) -> Range<u64> {
    let number = |s: &str| {
        s.trim()
            .parse()
            .unwrap_or_else(|_| panic!("AGL_GEN_SEEDS is `{text}`, not `N`, `FROM..TO` or `full`"))
    };
    if text == "full" {
        return FULL;
    }
    let seeds = match text.split_once("..") {
        Some((from, to)) => number(from)..number(to),
        None => number(text)..number(text) + 1,
    };
    assert!(
        !seeds.is_empty(),
        "AGL_GEN_SEEDS is `{text}`, which is none"
    );
    seeds
}

/// What seed `seed` found, how to see it again, and the smallest program
/// that fails so. Its files go under `dir`.
fn explained(dir: &Path, seed: u64, found: &Found) -> String {
    let program = Program::new(seed);
    let last = Mutex::new(found.text.clone());
    let workers = workers();
    let runners: Vec<Mutex<Runner>> = (0..workers)
        .map(|w| Mutex::new(Runner::new(dir.join(format!("shrink-{w}")))))
        .collect();
    let small = shrink::shrink(&program, workers, |worker, p| {
        let mut runner = runners.get(worker).unwrap().lock().unwrap();
        let name = format!("g{seed}t{worker}");
        match tried(&mut runner, &name, p, seed) {
            Err(again) if again.key == found.key => {
                *last.lock().unwrap() = again.text;
                true
            }
            _ => false,
        }
    });
    let repeat = std::env::var(REPEAT)
        .unwrap_or_else(|_| "AGL_GEN_SEEDS={} cargo test -p agl --test gen_suite".into())
        .replace("{}", &seed.to_string());
    let key = &found.key;
    format!(
        "\n=== seed {seed}: {key}\n{}\nrepeat: {repeat}\nshrunk from {} operations to {} (`Io` seed {seed}):\n{}",
        last.into_inner().unwrap(),
        shrink::count(&program.ops),
        shrink::count(&small.ops),
        render::source(&small)
    )
}

fn workers() -> usize {
    std::thread::available_parallelism()
        .map_or(4, usize::from)
        .max(2)
}

/// What shrinking counts on: with any of its operations left out, a program
/// still checks.
#[test]
fn any_part_of_a_program_checks() {
    if only_seeds() {
        return;
    }
    let next = AtomicU64::new(FEW.start);
    std::thread::scope(|s| {
        for _ in 0..workers() {
            s.spawn(|| {
                loop {
                    let seed = next.fetch_add(1, Ordering::Relaxed);
                    if seed >= FEW.end {
                        return;
                    }
                    let mut rng = rng::Rng::new(!seed);
                    let part = Program {
                        ops: shrink::some(&Program::new(seed).ops, &mut rng),
                    };
                    let source = render::source(&part);
                    let name = format!("g{seed}");
                    if let Err(found) = run::step(&name, "lower", || run::lower(&source)) {
                        panic!("part of seed {seed}: {}\n{source}", found.text);
                    }
                }
            });
        }
    });
}

/// The suite must see what it is for: a build that leaves out one count
/// fails it. This runs it with a clang that builds each module without the
/// first call that starts with `call` in each of the program's functions. In a
/// program cut into units (design 1074) a helper has a name like theirs, so
/// there it is left out of the helpers too.
fn without(name: &str, call: &str, env: &[(&str, &str)]) -> Output {
    let cc = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("gen_suite-{name}-{}", std::process::id()));
    let clang = std::env::var("AGL_CLANG").unwrap_or_else(|_| "clang".into());
    std::fs::write(
        &cc,
        format!(
            "#!/bin/sh\nfor a; do\n  shift\n  case $a in\n  *.ll)\n    awk '/^define / {{ left = / @(f[0-9]+|u[0-9a-f]+[.][0-9]+)\\(/ }} left && index($0, \"  call void @{call}\") == 1 {{ left = 0; next }} {{ print }}' \"$a\" >\"$a.edited.ll\" || exit 1\n    a=$a.edited.ll\n    ;;\n  esac\n  set -- \"$@\" \"$a\"\ndone\nexec '{clang}' \"$@\"\n"
        ),
    )
    .unwrap();
    std::fs::set_permissions(&cc, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut suite = Command::new(std::env::current_exe().unwrap());
    suite
        .args(["--exact", "gen_suite", "--nocapture"])
        .env("AGL_CLANG", &cc)
        .env(SEEDS, "0..8")
        .envs(env.iter().copied());
    let out = suite.output().unwrap();
    let _ = std::fs::remove_file(&cc);
    out
}

/// Whether this run is for its seeds alone.
fn only_seeds() -> bool {
    std::env::var_os(SEEDS).is_some()
}

#[test]
fn a_retain_left_out_is_caught() {
    if only_seeds() {
        return;
    }
    let out = without("retain", "agl_rt_retain(", &[(WANT, "counts")]);
    assert!(out.status.success(), "{out:?}");
}

/// The program shown for it is small enough to read.
#[test]
fn a_release_left_out_is_caught_and_shrunk() {
    if only_seeds() {
        return;
    }
    let out = without("release", "agl_rt_release(", &[]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{err}");
    let counts = err.split("\n=== seed ").find(|shown| {
        shown
            .lines()
            .next()
            .is_some_and(|l| l.ends_with(": counts"))
    });
    let shown = counts.unwrap_or_else(|| panic!("no wrong count: {err}"));
    let (_, left) = shown.split_once(" operations to ").unwrap();
    let left: usize = left.split(' ').next().unwrap().parse().unwrap();
    assert!(left <= 3, "{err}");
}
