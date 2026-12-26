//! What a long run of a compiled program holds (design 926, Part D): the
//! most records alive at once must not grow with how long it ran. The
//! program of `fixtures/leaks` does one thing a given number of times
//! under the simulated `Io`, so its counts are the same every run, and
//! the runtime writes them to the `AGL_RT_STATS` file.

// reason: a test harness; a failed setup step should stop the test.
#![allow(clippy::panic, clippy::expect_used, clippy::unwrap_used)]

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use agl::driver;

/// The fixture, linked as a simulated build into a directory of its own.
fn build(name: &str) -> PathBuf {
    let case = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/leaks");
    let (report, prog) = driver::load(&case, driver::Checks::All).expect("load the fixture");
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("leaks");
    std::fs::create_dir_all(&dir).expect("create the test's directory");
    let exe = dir.join(name);
    let opts = agl_llvm::Options {
        simulate: Some(agl_llvm::Simulate {
            seed: 1,
            trace: dir
                .join(format!("{name}.trace"))
                .to_string_lossy()
                .into_owned(),
        }),
        ..driver::options(report.limits)
    };
    driver::link(&prog, &exe, opts).expect("link the fixture");
    exe
}

/// The counters of `rounds` rounds of `load`, by name.
fn counts(exe: &Path, load: &str, rounds: u32) -> HashMap<String, i64> {
    let stats = exe.with_extension(format!("{load}.{rounds}"));
    let _ = std::fs::remove_file(&stats);
    let out = Command::new(exe)
        .args([load, &rounds.to_string()])
        .env("AGL_RT_STATS", &stats)
        .output()
        .expect("run the fixture");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "done\n",
        "{load}: {out:?}"
    );
    std::fs::read_to_string(&stats)
        .expect("the counters")
        .lines()
        .filter_map(|l| {
            let (k, v) = l.split_once(' ')?;
            Some((k.to_string(), v.parse().ok()?))
        })
        .collect()
}

/// Each load that starts a task a round, and the most task records it may
/// hold at once, however many rounds it runs.
#[test]
fn a_long_run_holds_no_more_task_records_than_a_short_one() {
    let exe = build("tasks");
    let mut wrong = Vec::new();
    for load in [
        "serve",
        "trap",
        "http",
        "chunks",
        "lines",
        "join",
        "cancel",
        "cancel-late",
        "cancel-handle",
        "abandon",
        "abandon-late",
        "abandon-trap",
        "group",
        "each",
    ] {
        let peaks = [20, 400].map(|rounds| {
            let got = counts(&exe, load, rounds);
            assert_eq!(got.get("live"), Some(&0), "{load}: objects at exit");
            assert_eq!(got.get("tasks"), Some(&0), "{load}: records at exit");
            *got.get("tasks-peak").expect("a peak")
        });
        // The order the tasks run in moves the peak by a few.
        if peaks[1] > peaks[0] + 4 {
            wrong.push(format!("{load}: at most {} then {}", peaks[0], peaks[1]));
        }
    }
    assert!(wrong.is_empty(), "records kept:\n{}", wrong.join("\n"));
}

/// Each load that narrows a capability a pass, and the most views it may
/// hold at once.
#[test]
fn a_long_run_holds_no_more_views_than_a_short_one() {
    let exe = build("views");
    let mut wrong = Vec::new();
    for load in [
        "only",
        "dir",
        "view-while",
        "view-while-let",
        "view-list",
        "view-map",
        "view-seq",
        "view-call",
        "view-value",
        "view-trap",
    ] {
        let peaks = [20, 400].map(|rounds| {
            let got = counts(&exe, load, rounds);
            assert_eq!(got.get("live"), Some(&0), "{load}: objects at exit");
            *got.get("views-peak").expect("a peak")
        });
        if peaks[0] == 0 || peaks[1] != peaks[0] {
            wrong.push(format!("{load}: at most {} then {}", peaks[0], peaks[1]));
        }
    }
    assert!(wrong.is_empty(), "views kept:\n{}", wrong.join("\n"));
}

/// The same of the interpreter: the records of each kind a simulated run
/// holds at once.
#[test]
fn a_long_interpreted_run_holds_no_more_records_than_a_short_one() {
    let case = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/leaks");
    let (report, prog) = driver::load(&case, driver::Checks::All).expect("load the fixture");
    let peaks = |load: &str, rounds: u32| {
        let args = [load.to_string(), rounds.to_string()];
        let end = agl_interp::run_main_simulated(&prog, &args, report.limits, 1);
        assert_eq!(end.stdout, "done\n", "{load}: {}", end.stderr);
        let p = end.peaks;
        [
            ("tasks", p.tasks),
            ("groups", p.groups),
            ("scopes", p.scopes),
            ("channels", p.channels),
            ("cells", p.cells),
            ("resources", p.resources),
        ]
    };
    let mut wrong = Vec::new();
    for load in [
        "serve",
        "trap",
        "http",
        "chunks",
        "lines",
        "join",
        "cancel",
        "cancel-late",
        "cancel-handle",
        "abandon",
        "abandon-late",
        "abandon-trap",
        "after",
        "within",
        "group",
        "each",
        "isolate",
        "channel",
        "locked",
        "stream",
        "only",
        "dir",
        "fs",
    ] {
        // Channels, cells and resources go in batches of 64 where no
        // decision falls between them, so the short run has to fill one.
        for ((what, short), (_, long)) in peaks(load, 100).into_iter().zip(peaks(load, 800)) {
            if long > short + 8 {
                wrong.push(format!("{load}: at most {short} {what} then {long}"));
            }
        }
    }
    assert!(wrong.is_empty(), "records kept:\n{}", wrong.join("\n"));
}
