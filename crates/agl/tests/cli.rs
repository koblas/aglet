//! The `agl fmt` and `agl check` commands, run as a process: exit codes,
//! which files change, and what is printed (spec section 14).

// reason: a test harness; a failed setup step should stop the test.
#![allow(clippy::panic, clippy::expect_used, clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const CANONICAL: &str = "module m\n\nfn f(a: Int) -> Int {\n  a + 1\n}\n";
const MESSY: &str = "module m\n\nfn f(a: Int) -> Int {\n    a+1\n}\n";
const BROKEN: &str = "module m\n\nfn f(a: Int) -> Int {\n  a +\n";

/// A fresh, empty directory for one test.
fn dir(name: &str) -> PathBuf {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("cli")
        .join(name);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("create test dir");
    d
}

fn agl(args: &[&str], at: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_agl"))
        .args(args)
        .arg(at)
        .output()
        .expect("run agl")
}

fn code(o: &Output) -> i32 {
    o.status.code().expect("exit code")
}

fn read(p: &Path) -> String {
    std::fs::read_to_string(p).expect("read")
}

/// The names in `d`, so a test can see that no temporary file is left.
fn names(d: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(d)
        .expect("read dir")
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

#[test]
fn fmt_rewrites_a_file_not_in_canonical_form() {
    let d = dir("fmt_rewrites");
    let f = d.join("a.agl");
    std::fs::write(&f, MESSY).unwrap();
    let o = agl(&["fmt"], &d);
    assert_eq!(code(&o), 0, "{o:?}");
    assert_eq!(read(&f), CANONICAL);
    assert_eq!(names(&d), ["a.agl"]);
}

#[test]
fn fmt_leaves_a_canonical_file_alone() {
    let d = dir("fmt_canonical");
    let f = d.join("a.agl");
    std::fs::write(&f, CANONICAL).unwrap();
    let before = std::fs::metadata(&f).unwrap().modified().unwrap();
    let o = agl(&["fmt"], &f);
    assert_eq!(code(&o), 0, "{o:?}");
    assert_eq!(read(&f), CANONICAL);
    assert_eq!(std::fs::metadata(&f).unwrap().modified().unwrap(), before);
}

#[test]
fn fmt_leaves_a_file_with_syntax_errors_untouched() {
    let d = dir("fmt_syntax");
    let f = d.join("a.agl");
    std::fs::write(&f, BROKEN).unwrap();
    let o = agl(&["fmt"], &d);
    assert_eq!(code(&o), 1, "{o:?}");
    assert_eq!(read(&f), BROKEN);
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(
        err.contains("not formatted because it has syntax errors"),
        "{err}"
    );
    assert!(!err.contains("agl fix"), "{err}");
}

#[test]
fn check_reports_e0010_and_passes_a_canonical_file() {
    let d = dir("check");
    let f = d.join("a.agl");
    std::fs::write(&f, MESSY).unwrap();
    let o = agl(&["check"], &d);
    assert_eq!(code(&o), 1, "{o:?}");
    assert!(String::from_utf8_lossy(&o.stdout).contains("E0010"));
    assert_eq!(read(&f), MESSY, "check never writes");

    std::fs::write(&f, CANONICAL).unwrap();
    let o = agl(&["check"], &d);
    assert_eq!(code(&o), 0, "{o:?}");
    assert!(o.stdout.is_empty(), "{o:?}");
}

#[test]
fn no_agl_files_is_a_usage_error() {
    let d = dir("empty");
    for cmd in ["fmt", "check"] {
        let o = agl(&[cmd], &d);
        assert_eq!(code(&o), 2, "{cmd}: {o:?}");
        assert!(String::from_utf8_lossy(&o.stderr).contains("no .agl files"));
    }
}

#[test]
fn check_runs_the_names_pass_on_a_package() {
    let d = dir("package");
    std::fs::write(d.join("agl.toml"), "[package]\nname = \"app\"\n").unwrap();
    std::fs::create_dir_all(d.join("src")).unwrap();
    let main = d.join("src").join("main.agl");
    std::fs::write(
        &main,
        "module app\n\nfn f() -> Int {\n  let x = 1\n  return 0\n}\n",
    )
    .unwrap();
    let o = agl(&["check"], &d);
    assert_eq!(code(&o), 1, "{o:?}");
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(
        out.contains("src/main.agl") && out.contains("E0161"),
        "{out}"
    );

    std::fs::write(
        &main,
        "module app\n\nfn f() -> Int {\n  let x = 1\n  return x\n}\n",
    )
    .unwrap();
    let o = agl(&["check"], &d);
    assert_eq!(code(&o), 0, "{o:?}");
    assert!(o.stdout.is_empty(), "{o:?}");
}
