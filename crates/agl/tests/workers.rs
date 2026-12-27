//! How many workers a built program asks the host for, and what it does when
//! the host has none to give (design 997, choice 8 and "Errors and recovery";
//! BK-146). Neither can be told from what a program prints, so the program is
//! linked with a `pthread_create` of the test's own, which says that it was
//! asked and refuses: clang is a wrapper (`AGL_CLANG`) that adds it.

// reason: a test harness; a failed setup step should stop the test.
#![allow(clippy::panic, clippy::expect_used, clippy::unwrap_used)]

// reason: the other suites share more of it.
#[allow(dead_code)]
mod common;

use common::output_within;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Refuses each thread, as `EAGAIN` does, and says so.
const REFUSE: &str = "#include <errno.h>
#include <unistd.h>
int pthread_create(void *t, const void *a, void *(*f)(void *), void *x) {
  (void)t; (void)a; (void)f; (void)x;
  return write(2, \"asked\\n\", 6) == 6 ? EAGAIN : EINVAL;
}
";

/// A program with several calls of `par_map` that are worth a helper, one of
/// which traps.
fn case() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../conformance/agl-run/0371-build-par-map-counted-nested")
}

/// [`case`] built with [`REFUSE`].
fn refused() -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("workers");
    std::fs::create_dir_all(&dir).unwrap();
    let [exe, cc, refuse] = ["program", "cc", "refuse.c"].map(|f| dir.join(f));
    std::fs::write(&refuse, REFUSE).unwrap();
    let clang = std::env::var("AGL_CLANG").unwrap_or_else(|_| "clang".into());
    let wrapper = format!(
        "#!/bin/sh\nexec '{clang}' -fno-builtin \"$@\" '{}'\n",
        refuse.display()
    );
    std::fs::write(&cc, wrapper).unwrap();
    std::fs::set_permissions(&cc, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut agl = Command::new(env!("CARGO_BIN_EXE_agl"));
    agl.arg("build")
        .arg("-o")
        .arg(&exe)
        .env("AGL_CLANG", &cc)
        .current_dir(case());
    let out = output_within(agl, None).expect("`agl build` ends in time");
    assert!(out.status.success(), "{out:?}");
    exe
}

#[test]
fn a_program_asks_for_workers_as_told_and_goes_on_without() {
    let exe = refused();
    let printed = std::fs::read_to_string(case().join("stdout")).unwrap();
    for (workers, asked) in [
        // Once refused it does not ask again, though it has more calls.
        (Some("4"), 1),
        (Some("256"), 1),
        (Some("1"), 0),
        // Not a number of workers it may have: one.
        (Some("0"), 0),
        (Some("257"), 0),
        (Some("x"), 0),
        (Some(""), 0),
        (None, 0),
    ] {
        let mut program = Command::new(&exe);
        program.env_remove("AGL_RT_STATS").env_remove("AGL_WORKERS");
        if let Some(n) = workers {
            program.env("AGL_WORKERS", n);
        }
        let out = output_within(program, None).expect("the program ends in time");
        assert!(out.status.success(), "AGL_WORKERS={workers:?}: {out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout), printed);
        assert_eq!(
            String::from_utf8_lossy(&out.stderr),
            "asked\n".repeat(asked),
            "AGL_WORKERS={workers:?}"
        );
    }
}
