//! Checks the program that `bench/check_growth.py` writes. CI times `agl
//! check` on it in the benchmark job, which a change to the checker alone
//! skips. So a new error in that program would first fail the next pull
//! request that runs the job, whatever that one changes.

// reason: a test harness; a failed run should stop the test.
#![allow(clippy::expect_used)]

use std::path::Path;
use std::process::Command;

#[test]
fn the_growth_program_checks_clean() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("growth-program");
    // Left by the run before; the script wants a directory that is not there.
    let _ = std::fs::remove_dir_all(&dir);
    let out = Command::new("python3")
        .arg(repo.join("bench/check_growth.py"))
        .args(["--agl", env!("CARGO_BIN_EXE_agl")])
        .args(["--sizes", "10000", "--keep"])
        .arg(&dir)
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .output()
        .expect("python3 runs");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
