//! The kept runs of `common/reuse.rs`: what is read back, and when nothing
//! is.

// reason: a test harness; a failed setup step should stop the test.
#![allow(clippy::panic, clippy::expect_used, clippy::unwrap_used)]

// reason: the suites use the rest.
#[allow(dead_code)]
#[path = "common/reuse.rs"]
mod reuse;

use reuse::{Run, Store, dir, name, output, parts};
use std::ffi::OsString;
use std::path::PathBuf;
use std::process::Command;

fn scratch(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("reuse")
        .join(name)
}

#[test]
fn a_kept_run_reads_back_the_same() {
    let kept = Store::empty(&scratch("same")).kept(&[b"module"]);
    let run: Run = vec![Some(b"out\n".to_vec()), None, Some(Vec::new())];
    assert_eq!(kept.read(3), None, "nothing is kept yet");
    kept.keep(&run);
    assert_eq!(kept.read(3), Some(run));
    assert_eq!(kept.read(2), None, "a run of another shape");
    kept.forget();
    assert_eq!(kept.read(3), None, "it is forgotten");
}

#[test]
fn a_damaged_run_is_not_read() {
    let dir = scratch("damaged");
    let kept = Store::empty(&dir).kept(&[b"module"]);
    kept.keep(&vec![Some(b"first".to_vec()), Some(b"second".to_vec())]);
    let at = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.extension().is_some_and(|x| x == "run"))
        .unwrap();
    let whole = std::fs::read(&at).unwrap();
    for len in 0..whole.len() {
        std::fs::write(&at, &whole[..len]).unwrap();
        assert_eq!(kept.read(2), None, "cut to {len} bytes");
    }
    std::fs::write(&at, [whole.as_slice(), b"x"].concat()).unwrap();
    assert_eq!(kept.read(2), None, "a byte too many");
}

#[test]
fn an_output_keeps_its_status_and_both_streams() {
    let ran = |script: &str| Command::new("sh").args(["-c", script]).output().unwrap();
    for out in [ran("echo a; echo b >&2; exit 101"), ran("kill -9 $$")] {
        assert_eq!(output(&parts(&out)), Some(out));
    }
}

#[test]
fn each_part_and_its_bounds_change_the_name() {
    let names = [
        name(&[b"ab", b"c"]),
        name(&[b"a", b"bc"]),
        name(&[b"abc"]),
        name(&[b"ab", b"d"]),
        name(&[b"ab", b"c", b""]),
    ];
    for (i, a) in names.iter().enumerate() {
        assert!(!names[i + 1..].contains(a), "{names:?}");
    }
    assert_eq!(names[0], name(&[b"ab", b"c"]));
}

#[test]
fn runs_are_kept_only_when_asked_and_never_for_another_clang() {
    let given = |vars: &[(&str, &str)]| {
        dir(&|n| {
            let found = vars.iter().find(|(k, _)| *k == n);
            found.map(|(_, v)| OsString::from(v))
        })
    };
    assert_eq!(given(&[]), None);
    assert_eq!(given(&[("AGL_TEST_REUSE", "")]), None);
    assert_eq!(given(&[("AGL_TEST_REUSE", "/k")]), Some("/k".into()));
    let wrapped = [("AGL_TEST_REUSE", "/k"), ("AGL_CLANG", "clang")];
    assert_eq!(given(&wrapped), None);
}
