//! The `agl fmt`, `agl check` and `agl fix` commands, run as a process: exit codes,
//! which files change, and what is printed (spec section 14).

// reason: a test harness; a failed setup step should stop the test.
#![allow(clippy::panic, clippy::expect_used, clippy::unwrap_used)]

use agl::guide;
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
    assert!(String::from_utf8_lossy(&o.stdout).contains("format-file-not-canonical"));
    assert_eq!(read(&f), MESSY, "check never writes");

    std::fs::write(&f, CANONICAL).unwrap();
    let o = agl(&["check"], &d);
    assert_eq!(code(&o), 0, "{o:?}");
    assert!(o.stdout.is_empty(), "{o:?}");
}

/// A reader that stops early (`agl check | head`) closes the pipe while
/// `agl` is still printing: the run ends with the status it decided,
/// not a panic (#249). The output is well past a pipe's buffer, so
/// writes are still pending when the pipe closes.
#[test]
fn check_keeps_its_status_when_the_output_pipe_closes() {
    let d = dir("check_closed_pipe");
    for i in 0..400 {
        std::fs::write(d.join(format!("f{i:04}.agl")), MESSY).unwrap();
    }
    let mut child = Command::new(env!("CARGO_BIN_EXE_agl"))
        .arg("check")
        .arg(&d)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("run agl");
    drop(child.stdout.take());
    let o = child.wait_with_output().expect("wait for agl");
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(!err.contains("panicked"), "{err}");
    assert!(!err.contains("internal error"), "{err}");
    assert_eq!(code(&o), 1, "{o:?}");
}

/// `agl fmt` checks the package a file belongs to and removes each
/// conversion to the type its value already has (E0010, design 050):
/// nested ones, and one whose argument keeps its parentheses. A
/// conversion that changes the type stays.
#[test]
fn test_fmt_removes_a_conversion_to_the_same_type() {
    let d = dir("fmt_conversion");
    std::fs::write(d.join("agl.toml"), "[package]\nname = \"app\"\n").unwrap();
    std::fs::create_dir_all(d.join("src")).unwrap();
    let f = d.join("src/main.agl");
    let before = "module app\n\nfn f(x: Int16; y: Int16) -> Int {\n  let a = Int16(Int16(x))\n  let b = Int16(a - y).wrapping_add(y)\n  return Int(b)\n}\n";
    let after = "module app\n\nfn f(x: Int16; y: Int16) -> Int {\n  let a = x\n  let b = (a - y).wrapping_add(y)\n  return Int(b)\n}\n";
    std::fs::write(&f, before).unwrap();
    let o = agl(&["fmt"], &f);
    assert_eq!(code(&o), 0, "{o:?}");
    assert_eq!(read(&f), after);
    let o = agl(&["check"], &d);
    assert_eq!(code(&o), 0, "{o:?}");
}

/// A package with a path dependency at `d`: `b.one()` returns `Int`.
fn package_with_dependency(d: &Path, main: &str) {
    std::fs::write(
        d.join("agl.toml"),
        "[package]\nname = \"app\"\n\n[dependencies]\nb = { path = \"b\" }\n",
    )
    .unwrap();
    std::fs::create_dir_all(d.join("src")).unwrap();
    std::fs::write(d.join("src/main.agl"), main).unwrap();
    std::fs::create_dir_all(d.join("b/src/m")).unwrap();
    std::fs::write(d.join("b/agl.toml"), "[package]\nname = \"b\"\n").unwrap();
    std::fs::write(
        d.join("b/src/main.agl"),
        "module b\n\npub fn one() -> Int { 1 }\n",
    )
    .unwrap();
    std::fs::write(
        d.join("b/src/m/m.agl"),
        "module b.m\n\npub fn two() -> Int { 2 }\n",
    )
    .unwrap();
}

/// `agl fmt` judges a conversion as `agl check` does, with the package's
/// dependencies loaded (design 62).
#[test]
fn test_fmt_removes_a_conversion_of_a_dependency_call() {
    let d = dir("fmt_conversion_dependency");
    let before = "module app\n\nimport b\n\nfn f() -> Int {\n  Int(b.one())\n}\n";
    let after = "module app\n\nimport b\n\nfn f() -> Int {\n  b.one()\n}\n";
    package_with_dependency(&d, before);
    let f = d.join("src/main.agl");
    let o = agl(&["fmt"], &f);
    assert_eq!(code(&o), 0, "{o:?}");
    assert_eq!(read(&f), after);
    let o = agl(&["check"], &d);
    assert_eq!(code(&o), 0, "{o:?}");
}

/// A dependency file that exists but cannot be read stops the check, exit
/// 2, naming it, as a root file does; it is not a missing module.
#[cfg(unix)]
#[test]
fn check_stops_on_an_unreadable_dependency_file() {
    use std::os::unix::fs::PermissionsExt;
    let d = dir("check_unreadable_dependency");
    package_with_dependency(
        &d,
        "module app\n\nimport b.m\n\npub fn f() -> Int {\n  m.two()\n}\n",
    );
    let o = agl(&["check"], &d);
    assert_eq!(code(&o), 0, "{o:?}");
    let f = d.join("b/src/m/m.agl");
    std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o000)).unwrap();
    // Running as root, the file is still readable: nothing to test.
    let readable = std::fs::read(&f).is_ok();
    let o = agl(&["check"], &d);
    std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o644)).unwrap();
    if readable {
        return;
    }
    assert_eq!(code(&o), 2, "{o:?}");
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("m.agl"), "{err}");
    assert!(o.stdout.is_empty(), "{o:?}");
}

/// A file in a package but outside `src/` and `spec/`, or in a package
/// whose manifest does not read, is only formatted: the type pass is best
/// effort.
#[test]
fn test_fmt_keeps_a_conversion_the_package_does_not_check() {
    let text = "module app\n\nfn f(x: Int) -> Int {\n  Int(x)\n}\n";
    let d = dir("fmt_conversion_outside_src");
    std::fs::write(d.join("agl.toml"), "[package]\nname = \"app\"\n").unwrap();
    std::fs::create_dir_all(d.join("examples")).unwrap();
    let f = d.join("examples/main.agl");
    std::fs::write(&f, text).unwrap();
    let o = agl(&["fmt"], &f);
    assert_eq!(code(&o), 0, "{o:?}");
    assert_eq!(read(&f), text);

    let d = dir("fmt_conversion_bad_manifest");
    std::fs::write(d.join("agl.toml"), "[package\n").unwrap();
    std::fs::create_dir_all(d.join("src")).unwrap();
    let f = d.join("src/main.agl");
    std::fs::write(&f, text).unwrap();
    let o = agl(&["fmt"], &f);
    assert_eq!(code(&o), 0, "{o:?}");
    assert_eq!(read(&f), text);
}

/// A comment inside the parentheses keeps them: only the type name goes.
#[test]
fn test_fmt_keeps_a_comment_inside_a_conversion() {
    let d = dir("fmt_conversion_comment");
    std::fs::write(d.join("agl.toml"), "[package]\nname = \"app\"\n").unwrap();
    std::fs::create_dir_all(d.join("src")).unwrap();
    let f = d.join("src/main.agl");
    let before = "module app\n\nfn f(x: Int16) -> Int16 {\n  let a = Int16( // keep me\n    x)\n  return a\n}\n";
    std::fs::write(&f, before).unwrap();
    let o = agl(&["fmt"], &f);
    assert_eq!(code(&o), 0, "{o:?}");
    let after = read(&f);
    assert!(after.contains("// keep me"), "{after}");
    assert!(!after.contains("Int16("), "{after}");
}

/// Nested conversions of a literal go in one pass, the type moving onto a
/// binding that has none: the package then checks clean.
#[test]
fn test_fmt_removes_nested_literal_conversions_at_once() {
    let d = dir("fmt_conversion_nested_literal");
    std::fs::write(d.join("agl.toml"), "[package]\nname = \"app\"\n").unwrap();
    std::fs::create_dir_all(d.join("src")).unwrap();
    let f = d.join("src/main.agl");
    let before = "module app\n\nfn a() -> Int32 {\n  let x: Int32 = Int32(Int32(3))\n  let y = Int32(Int32(4))\n  return x + y\n}\n";
    let after = "module app\n\nfn a() -> Int32 {\n  let x: Int32 = 3\n  let y: Int32 = 4\n  return x + y\n}\n";
    std::fs::write(&f, before).unwrap();
    assert_eq!(code(&agl(&["fmt"], &f)), 0);
    assert_eq!(read(&f), after);
    let o = agl(&["check"], &d);
    assert_eq!(code(&o), 0, "{o:?}");
}

/// A literal conversion inside a doc-comment example goes as it would in
/// code, with the example's layout (design 428, F-29); a package whose
/// examples are canonical is left alone.
#[test]
fn test_fmt_removes_a_literal_conversion_inside_an_example() {
    let d = dir("fmt_conversion_in_example");
    std::fs::write(
        d.join("agl.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2027\"\n",
    )
    .unwrap();
    std::fs::create_dir_all(d.join("src")).unwrap();
    let f = d.join("src/main.agl");
    let doc = |line: &str| {
        format!(
            "module app\n\n/// Three.\n///\n/// ```\n/// {line}\n/// t.equal(x, want: three())\n\
             /// ```\npub fn three() -> Int32 {{ 3 }}\n"
        )
    };
    std::fs::write(&f, doc("let x = Int32(3)")).unwrap();
    let o = agl(&["fmt"], &f);
    assert_eq!(code(&o), 0, "{o:?}");
    assert_eq!(read(&f), doc("let x: Int32 = 3"));
    let o = agl(&["check"], &d);
    assert_eq!(code(&o), 0, "{o:?}");

    let o = agl(&["fmt"], &f);
    assert_eq!(code(&o), 0, "{o:?}");
    assert_eq!(read(&f), doc("let x: Int32 = 3"));
}

/// A package with a file that does not parse gets no type pass (F-16,
/// N-1): the other files are only formatted.
#[test]
fn test_fmt_keeps_a_conversion_beside_a_broken_file() {
    let d = dir("fmt_conversion_broken_sibling");
    std::fs::write(d.join("agl.toml"), "[package]\nname = \"app\"\n").unwrap();
    std::fs::create_dir_all(d.join("src")).unwrap();
    let text = "module app\n\nfn f(x: Int) -> Int {\n  Int(x)\n}\n";
    let f = d.join("src/main.agl");
    std::fs::write(&f, text).unwrap();
    std::fs::write(d.join("src/broken.agl"), "module app\n\nfn g( {\n").unwrap();
    let o = agl(&["fmt"], &f);
    assert_eq!(code(&o), 0, "{o:?}");
    assert_eq!(read(&f), text);
}

/// A line comment before the `)` of a conversion keeps the parentheses,
/// and `agl fmt` settles in one pass (CV-F).
#[test]
fn test_fmt_removes_a_conversion_with_a_comment_before_its_close_in_one_pass() {
    let d = dir("fmt_conversion_comment_close");
    std::fs::write(d.join("agl.toml"), "[package]\nname = \"app\"\n").unwrap();
    std::fs::create_dir_all(d.join("src")).unwrap();
    let f = d.join("src/main.agl");
    // `////` is a plain comment, as the lexer reads it.
    for (arg, c) in [
        ("x // c\n", "// c"),
        ("x, // c\n", "// c"),
        ("x // c\n  ,", "// c"),
        ("x //// c\n", "//// c"),
    ] {
        let after = format!(
            "module app\n\nfn f(x: Int16) -> Int16 {{\n  let a = (\n    x {c}\n  )\n  return a\n}}\n"
        );
        let before = format!(
            "module app\n\nfn f(x: Int16) -> Int16 {{\n  let a = Int16({arg})\n  return a\n}}\n"
        );
        std::fs::write(&f, before).unwrap();
        let o = agl(&["fmt"], &f);
        assert_eq!(code(&o), 0, "{o:?}");
        assert_eq!(read(&f), after, "{arg:?}");
        let o = agl(&["check"], &d);
        assert_eq!(code(&o), 0, "{arg:?}: {o:?}");
    }
}

/// `agl fmt` on a symlink writes through it: the link stays a link and
/// its target is formatted (FMT-S).
#[cfg(unix)]
#[test]
fn fmt_writes_through_a_symlink() {
    let d = dir("fmt_symlink");
    std::fs::create_dir_all(d.join("shared")).unwrap();
    let target = d.join("shared/m.agl");
    std::fs::write(&target, MESSY).unwrap();
    let link = d.join("main.agl");
    std::os::unix::fs::symlink("shared/m.agl", &link).unwrap();
    let o = agl(&["fmt"], &link);
    assert_eq!(code(&o), 0, "{o:?}");
    assert!(
        std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(read(&target), CANONICAL);
    assert_eq!(names(&d.join("shared")), ["m.agl"]);
    assert_eq!(names(&d), ["main.agl", "shared"]);
}

/// Outside a package there are no types: the conversion stays.
#[test]
fn test_fmt_keeps_a_conversion_outside_a_package() {
    let d = dir("fmt_conversion_loose");
    let f = d.join("a.agl");
    let text = "module m\n\nfn f(x: Int) -> Int {\n  Int(x)\n}\n";
    std::fs::write(&f, text).unwrap();
    let o = agl(&["fmt"], &f);
    assert_eq!(code(&o), 0, "{o:?}");
    assert_eq!(read(&f), text);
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
        out.contains("src/main.agl") && out.contains("name-binding-unused"),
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

/// Runs `git` in `d`; panics on failure.
fn git(d: &Path, args: &[&str]) {
    let o = Command::new("git")
        .arg("-C")
        .arg(d)
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.com",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .expect("run git");
    assert!(o.status.success(), "git {args:?}: {o:?}");
}

const API_PKG: &str = "module app\n\npub fn price(sku: String) -> Int {\n  sku.len()\n}\n";

#[test]
fn api_writes_checks_and_diffs() {
    let d = dir("api");
    std::fs::write(d.join("agl.toml"), "[package]\nname = \"app\"\n").unwrap();
    std::fs::create_dir_all(d.join("src/old")).unwrap();
    std::fs::write(d.join("src/main.agl"), API_PKG).unwrap();
    std::fs::write(d.join("src/old/api.agli"), "module app.old\n").unwrap();

    // A missing file and an orphan: `--check` fails and writes nothing.
    let o = agl(&["api", "--check"], &d);
    assert_eq!(code(&o), 1, "{o:?}");
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(
        out.contains(
            "src/api.agli:1:1-1:1: error[package-interface-missing] `src/api.agli` is missing"
        ),
        "{out}"
    );
    assert!(
        out.contains(
            "src/old/api.agli:1:1-1:15: error[package-interface-misplaced] `src/old/api.agli` is not in a module"
        ),
        "{out}"
    );
    assert!(!d.join("src/api.agli").exists());
    // `--json` gives the diagnostic shape.
    let o = agl(&["api", "--check", "--json"], &d);
    assert_eq!(code(&o), 1, "{o:?}");
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(
        out.contains("\"code\":\"package-interface-missing\""),
        "{out}"
    );

    // `agl api` writes the file and removes the orphan; `--check` passes.
    let o = agl(&["api"], &d);
    assert_eq!(code(&o), 0, "{o:?}");
    assert_eq!(
        read(&d.join("src/api.agli")),
        "module app\n\npub fn price(sku: String) -> Int\n"
    );
    assert!(!d.join("src/old/api.agli").exists());
    assert_eq!(code(&agl(&["api", "--check"], &d)), 0);

    // `--diff` against a commit: an added function is minor.
    git(&d, &["init", "-q"]);
    git(&d, &["add", "."]);
    git(&d, &["commit", "-q", "-m", "one"]);
    let more = format!("{API_PKG}\npub fn zero() -> Int {{ 0 }}\n");
    std::fs::write(d.join("src/main.agl"), more).unwrap();
    let o = agl(&["api", "--diff", "HEAD"], &d);
    assert_eq!(code(&o), 0, "{o:?}");
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(out.starts_with("minor\n"), "{out}");
    assert!(out.contains("added app.zero"), "{out}");

    // An unknown revision is a usage error.
    let o = agl(&["api", "--diff", "nope"], &d);
    assert_eq!(code(&o), 2);
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("unknown revision `nope`"), "{err}");
}

#[test]
fn api_on_a_package_with_errors_prints_diagnostics_only() {
    let d = dir("api_errors");
    std::fs::write(d.join("agl.toml"), "[package]\nname = \"app\"\n").unwrap();
    std::fs::create_dir_all(d.join("src")).unwrap();
    std::fs::write(
        d.join("src/main.agl"),
        "module app\n\npub fn f(n: Int) -> String {\n  n\n}\n",
    )
    .unwrap();
    // A committed file stays: no files is not "no modules".
    std::fs::write(d.join("src/api.agli"), "module app\n").unwrap();
    for args in [&["api"][..], &["api", "--check"]] {
        let o = agl(args, &d);
        assert_eq!(code(&o), 1, "{o:?}");
        let out = String::from_utf8_lossy(&o.stdout);
        assert!(out.contains("type-value-mismatch"), "{out}");
        assert!(!out.contains("package-interface-"), "{out}");
    }
    assert_eq!(read(&d.join("src/api.agli")), "module app\n");
}

#[test]
fn api_diff_needs_interface_files_at_the_revision() {
    let d = dir("api_no_files");
    std::fs::write(d.join("agl.toml"), "[package]\nname = \"app\"\n").unwrap();
    std::fs::create_dir_all(d.join("src")).unwrap();
    std::fs::write(d.join("src/main.agl"), API_PKG).unwrap();
    git(&d, &["init", "-q"]);
    git(&d, &["add", "."]);
    git(&d, &["commit", "-q", "-m", "one"]);
    let o = agl(&["api", "--diff", "HEAD"], &d);
    assert_eq!(code(&o), 2, "{o:?}");
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("has no api.agli files"), "{err}");
    // `--check` and `--diff` are exclusive.
    assert_eq!(code(&agl(&["api", "--check", "--diff", "HEAD"], &d)), 2);
}

/// `--diff` on a package below the repository root reads the files at
/// the revision by their package-relative paths, and `--json` gives the
/// label and each change (API-D6).
#[test]
fn api_diff_in_a_package_below_the_repository_root() {
    let repo = dir("api_nested");
    let d = repo.join("pkgs/app");
    std::fs::create_dir_all(d.join("src")).unwrap();
    std::fs::write(d.join("agl.toml"), "[package]\nname = \"app\"\n").unwrap();
    std::fs::write(d.join("src/main.agl"), API_PKG).unwrap();
    assert_eq!(code(&agl(&["api"], &d)), 0);
    git(&repo, &["init", "-q"]);
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "one"]);
    std::fs::write(d.join("src/main.agl"), "module app\n").unwrap();
    let o = agl(&["api", "--diff", "HEAD"], &d);
    assert_eq!(code(&o), 0, "{o:?}");
    let out = String::from_utf8_lossy(&o.stdout);
    assert_eq!(out, "major\n  removed app.price\n");
    let o = agl(&["--json", "api", "--diff", "HEAD"], &d);
    assert_eq!(code(&o), 0, "{o:?}");
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).expect("json");
    assert_eq!(
        v,
        serde_json::json!({
            "label": "major",
            "changes": [{ "module": "app", "item": "price", "change": "removed" }],
        })
    );
}

/// An orphaned `api.agli` that cannot be removed is reported, with exit
/// status 2.
#[cfg(unix)]
#[test]
fn api_reports_an_orphan_it_cannot_remove() {
    use std::os::unix::fs::PermissionsExt;
    let d = dir("api_orphan_locked");
    std::fs::write(d.join("agl.toml"), "[package]\nname = \"app\"\n").unwrap();
    std::fs::create_dir_all(d.join("src/old")).unwrap();
    std::fs::write(d.join("src/main.agl"), API_PKG).unwrap();
    std::fs::write(
        d.join("src/api.agli"),
        "module app\n\npub fn price(sku: String) -> Int\n",
    )
    .unwrap();
    std::fs::write(d.join("src/old/api.agli"), "module app.old\n").unwrap();
    let locked = d.join("src/old");
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o555)).unwrap();
    let o = agl(&["api"], &d);
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
    if !d.join("src/old/api.agli").exists() {
        // Running as root: the directory's mode does not stop the removal.
        return;
    }
    assert_eq!(code(&o), 2, "{o:?}");
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("src/old/api.agli"), "{err}");
}

/// A package in a fresh directory: `agl.toml` and the given source files.
fn package(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let d = dir(name);
    std::fs::write(d.join("agl.toml"), "[package]\nname = \"app\"\n").expect("write");
    for (path, text) in files {
        let p = d.join(path);
        std::fs::create_dir_all(p.parent().expect("parent")).expect("mkdir");
        std::fs::write(p, text).expect("write");
    }
    d
}

fn agl_test(args: &[&str], at: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_agl"))
        .arg("test")
        .args(args)
        .current_dir(at)
        .output()
        .expect("run agl")
}

const TWO_TESTS: &str = "module app\n\nfn test_adds(t: Test) {\n  t.equal(1 + 1, want: 2)\n}\n\nfn test_subtracts(t: Test) {\n  t.equal(2 - 1, want: 0)\n}\n";

#[test]
fn test_filter_keeps_matching_names() {
    let d = package(
        "test-filter",
        &[
            ("src/main.agl", "module app\n"),
            ("src/main_test.agl", TWO_TESTS),
        ],
    );
    let all = agl_test(&[], &d);
    assert_eq!(code(&all), 1);
    let only = agl_test(&["test_adds"], &d);
    assert_eq!(code(&only), 0, "{only:?}");
    let text = String::from_utf8_lossy(&only.stdout);
    assert_eq!(text, "ok    app.test_adds\n\n1 test: 1 passed, 0 failed\n");
    let none = agl_test(&["nothing"], &d);
    assert_eq!(code(&none), 0);
    assert_eq!(
        String::from_utf8_lossy(&none.stdout),
        "0 tests: 0 passed, 0 failed\n"
    );
}

#[test]
fn test_outside_a_package_is_a_usage_error() {
    let d = dir("test-no-package");
    let o = agl_test(&[], &d);
    assert_eq!(code(&o), 2);
    assert!(String::from_utf8_lossy(&o.stderr).contains("no agl.toml"));
}

/// `agl test --json` (decision TL-4): one object per test, then the
/// summary, with the fields the text report prints.
#[test]
fn test_json_reports_each_test_and_its_trap() {
    let tests = "module app\n\nfn test_traps(t: Test) {\n  t.equal(later(), want: 0)\n}\n\nfn test_adds(t: Test) {\n  t.equal(1 + 1, want: 3)\n}\n";
    let d = package(
        "test-json",
        &[
            ("src/main.agl", "module app\n\nfn later() -> Int { todo }\n"),
            ("src/main_test.agl", tests),
        ],
    );
    let o = agl_test(&["--json"], &d);
    assert_eq!(code(&o), 1);
    let lines: Vec<serde_json::Value> = String::from_utf8_lossy(&o.stdout)
        .lines()
        .map(|l| serde_json::from_str(l).expect("one JSON object per line"))
        .collect();
    assert_eq!(
        lines,
        vec![
            serde_json::json!({
                "test": "app.test_traps",
                "passed": false,
                "seed": 0,
                "failures": [{
                    "kind": "trap",
                    "trap": "Todo",
                    "message": "trap Todo: reached `todo`",
                    "lines": [],
                    "span": { "file": "src/main.agl", "start": { "line": 3, "col": 21 } },
                    "return_trace": [],
                    "return_trace_dropped": 0,
                }],
            }),
            serde_json::json!({
                "test": "app.test_adds",
                "passed": false,
                "seed": 0,
                "failures": [{
                    "kind": "check",
                    "trap": null,
                    "message": "t.equal: the values differ",
                    "lines": ["  got:  2", "  want: 3"],
                    "span": { "file": "src/main_test.agl", "start": { "line": 8, "col": 3 } },
                    "return_trace": [],
                    "return_trace_dropped": 0,
                }],
            }),
            serde_json::json!({ "summary": { "tests": 2, "passed": 0, "failed": 2 } }),
        ]
    );
}

/// `--json` kinds of the three stops that are not traps (design 063): a
/// test past its step budget (TL-13), a foreign call with no stand-in
/// (SI-1), and a test API used against its rule (SI-2).
#[test]
fn test_json_reports_steps_no_stand_in_and_misuse() {
    let d = package(
        "test-json-steps",
        &[
            (
                "agl.toml",
                "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2027\"\n\n[grants]\nforeign = [\"app\"]\n\n[bootstrap.limits]\nsteps = 1000\n",
            ),
            (
                "src/main.agl",
                "module app\n\nforeign fn bound(size: Int) -> Int = \"bound\"\n\npub fn spin() {\n  for {}\n}\n\npub fn twice(n: Int) -> Int {\n  bound(n) * 2\n}\n",
            ),
            (
                "src/main_test.agl",
                "module app\n\nimport std.testing\n\nfn test_spins(t: Test) {\n  spin()\n}\n\nfn test_binds(t: Test) {\n  t.equal(twice(1), want: 2)\n}\n\nfn test_misuses(t: Test) {\n  testing.stand_in(t.io, twice, with: twice)\n}\n",
            ),
        ],
    );
    let o = agl_test(&["--json"], &d);
    assert_eq!(code(&o), 1, "{o:?}");
    let lines: Vec<serde_json::Value> = String::from_utf8_lossy(&o.stdout)
        .lines()
        .map(|l| serde_json::from_str(l).expect("one JSON object per line"))
        .collect();
    let first = |i: usize| lines.get(i).and_then(|t| t["failures"].get(0)).cloned();
    let spins = first(0).expect("a failure");
    assert_eq!(spins["kind"], "steps");
    assert_eq!(spins["trap"], serde_json::Value::Null);
    assert_eq!(
        spins["message"],
        "did not finish within 1000 evaluation steps"
    );
    assert_eq!(spins["lines"], serde_json::json!(["the test was running"]));
    let binds = first(1).expect("a failure");
    assert_eq!(binds["kind"], "no-stand-in");
    assert_eq!(
        binds["message"],
        "no stand-in for foreign function `app.bound`: register one with `testing.stand_in`"
    );
    let misuses = first(2).expect("a failure");
    assert_eq!(misuses["kind"], "misuse");
    assert_eq!(misuses["trap"], serde_json::Value::Null);
    assert_eq!(
        misuses["message"],
        "`testing.stand_in`: the target is not a foreign function"
    );
}

/// `--json` of a test that returned `Err` (decision TR-5): its return
/// trace as an array of spans, origin first; and the seed of the run
/// reported, here the base seed `--seed` gave (SD-2).
#[test]
fn test_json_reports_the_return_trace_and_the_seed() {
    let src = "module app\n\npub fn parse(s: String) -> Result<Int, String> {\n  Err(s)\n}\n";
    let tests = "module app\n\nfn test_parses(t: Test) -> Result<(), String> {\n  let n = parse(\"x\")?\n  t.equal(n, want: 1)\n  return Ok(())\n}\n";
    let d = package(
        "test-json-trace",
        &[("src/main.agl", src), ("src/main_test.agl", tests)],
    );
    let o = agl_test(&["--json", "--seed", "7"], &d);
    assert_eq!(code(&o), 1);
    let first: serde_json::Value = serde_json::from_str(
        String::from_utf8_lossy(&o.stdout)
            .lines()
            .next()
            .expect("a line"),
    )
    .expect("JSON");
    assert_eq!(first["seed"], 7);
    assert_eq!(
        first["failures"][0]["return_trace"],
        serde_json::json!([
            { "file": "src/main.agl", "start": { "line": 4, "col": 3 } },
            { "file": "src/main_test.agl", "start": { "line": 4, "col": 21 } },
        ])
    );
    assert_eq!(first["failures"][0]["return_trace_dropped"], 0);
}

/// `--json` counts the positions a trace dropped (TR-5).
#[test]
fn test_json_reports_dropped_positions() {
    let src = "module app\n\npub fn deep(n: Int) -> Result<Int, String> {\n  if n == 0 {\n    return Err(\"deep\")\n  }\n  let v = deep(n - 1)?\n  return Ok(v)\n}\n";
    let tests = "module app\n\nfn test_deep(t: Test) -> Result<(), String> {\n  let n = deep(20)?\n  t.equal(n, want: 0)\n  return Ok(())\n}\n";
    let d = package(
        "test-json-dropped",
        &[("src/main.agl", src), ("src/main_test.agl", tests)],
    );
    let first = first_json(&agl_test(&["--json"], &d));
    assert_eq!(first["seed"], 0);
    let trace = &first["failures"][0]["return_trace"];
    assert_eq!(trace.as_array().map(Vec::len), Some(16));
    assert_eq!(first["failures"][0]["return_trace_dropped"], 6);
}

/// `--json` reports the further seed `--explore` failed under (SD-1):
/// the test pins seed 0's interleaving, which seed 1 does not give.
#[test]
fn test_json_reports_the_explored_seed() {
    let src = "module app\n\npub fn chatter(io: Io, name: String) -> Result<Int, Cancelled> {\n  for i in 0..<2 {\n    io.console.print(f\"{name} {i}\")?\n  }\n  return Ok(2)\n}\n";
    let tests = "module app\n\nimport std.testing\n\nfn test_order(t: Test) -> Result<(), Cancelled> {\n  let n = t.io\n    .group(fn(g) -> Result<Int, Cancelled> {\n      let a = g.spawn(fn(io) { chatter(io, \"a\") })\n      let b = g.spawn(fn(io) { chatter(io, \"b\") })\n      return Ok(a.join()? + b.join()?)\n    })?\n  t.equal(n, want: 4)\n  t.equal(testing.printed(t.io), want: [\"a 0\", \"b 0\", \"a 1\", \"b 1\"])\n  return Ok(())\n}\n";
    let d = package(
        "test-json-explore",
        &[("src/main.agl", src), ("src/main_test.agl", tests)],
    );
    assert_eq!(code(&agl_test(&[], &d)), 0);
    let first = first_json(&agl_test(&["--json", "--explore", "3"], &d));
    assert_eq!(first["passed"], false);
    assert_eq!(first["seed"], 1);
}

/// The first line of a `--json` run, as JSON.
fn first_json(o: &std::process::Output) -> serde_json::Value {
    let text = String::from_utf8_lossy(&o.stdout);
    serde_json::from_str(text.lines().next().expect("a line")).expect("JSON")
}

/// `--seed` and `--explore` take a whole number from 0 to 2^64 - 1;
/// anything else is a usage error (decision SD-1). `--explore 0` runs the
/// base seed alone, as no flag does.
#[test]
fn test_seed_and_explore_values() {
    let d = package(
        "test-seed-values",
        &[
            ("src/main.agl", "module app\n"),
            ("src/main_test.agl", TWO_TESTS),
        ],
    );
    for flags in [
        &["--seed", "-1"][..],
        &["--seed", "x"],
        &["--seed", "18446744073709551616"],
        &["--explore", "-1"],
        &["--explore", "x"],
    ] {
        let o = agl_test(flags, &d);
        assert_eq!(code(&o), 2, "{flags:?}");
        assert!(o.stdout.is_empty(), "{flags:?}");
    }
    let plain = agl_test(&[], &d);
    let zero = agl_test(&["--explore", "0"], &d);
    assert_eq!(code(&zero), code(&plain));
    assert_eq!(zero.stdout, plain.stdout);
    let top = agl_test(&["--seed", "18446744073709551615"], &d);
    assert_eq!(code(&top), code(&plain));
}

/// A package that does not check prints diagnostic objects under `--json`.
#[test]
fn test_json_of_a_package_that_does_not_check() {
    let d = package(
        "test-json-check",
        &[
            ("src/main.agl", "module app\n\nlet later: Int = todo\n"),
            ("src/main_test.agl", TWO_TESTS),
        ],
    );
    let o = agl_test(&["--json"], &d);
    assert_eq!(code(&o), 1);
    let text = String::from_utf8_lossy(&o.stdout);
    let first: serde_json::Value =
        serde_json::from_str(text.lines().next().expect("a line")).expect("JSON");
    assert_eq!(first["code"], "type-constant-traps", "{text}");
}

#[test]
fn test_flags_not_built_yet_exit_2() {
    let d = package(
        "test-flags",
        &[
            ("src/main.agl", "module app\n"),
            ("src/main_test.agl", TWO_TESTS),
        ],
    );
    for flags in [&["--all"][..], &["--copies"]] {
        let o = agl_test(flags, &d);
        assert_eq!(code(&o), 2, "{flags:?}");
        assert!(o.stdout.is_empty(), "{flags:?}");
    }
}

/// The checker accepts a 20,000-term chain; lowering and running it must
/// not overflow the host stack (design 028, "Stack safety").
#[test]
fn test_runs_a_long_operator_chain() {
    let chain = vec!["1"; 20_000].join(" + ");
    let test =
        format!("module app\n\nfn test_sums(t: Test) {{\n  t.equal({chain}, want: 20000)\n}}\n");
    let d = package(
        "test-long-chain",
        &[
            ("src/main.agl", "module app\n"),
            ("src/main_test.agl", &test),
        ],
    );
    assert_eq!(code(&agl(&["fmt"], &d.join("src"))), 0);
    let o = agl_test(&[], &d);
    let text = String::from_utf8_lossy(&o.stdout);
    assert_eq!(code(&o), 0, "{}", text.get(..2000).unwrap_or(&text));
}

/// A chain past the nesting limit fails its test with a message, not an
/// abort, and the next test still runs.
#[test]
fn test_too_deep_a_chain_fails_cleanly() {
    let chain = vec!["1"; 150_000].join(" + ");
    let test = format!(
        "module app\n\nfn test_sums(t: Test) {{\n  t.equal({chain}, want: 150000)\n}}\n\nfn test_after(t: Test) {{\n  t.equal(1, want: 1)\n}}\n"
    );
    let d = package(
        "test-too-deep",
        &[
            ("src/main.agl", "module app\n"),
            ("src/main_test.agl", &test),
        ],
    );
    assert_eq!(code(&agl(&["fmt"], &d.join("src"))), 0);
    let o = agl_test(&[], &d);
    let text = String::from_utf8_lossy(&o.stdout);
    let shown = text.get(..2000).unwrap_or(&text);
    assert_eq!(code(&o), 1, "{shown}");
    assert!(text.contains("nests too deeply"), "{shown}");
    assert!(text.contains("ok    app.test_after"), "{shown}");
}

/// Unbounded recursion fails its test cleanly; the next test still runs.
#[test]
fn test_runaway_recursion_fails_cleanly() {
    let src = "module app\n\nfn down(n: Int) -> Int {\n  1 + down(n - 1)\n}\n";
    let tests = "module app\n\nfn test_deep(t: Test) {\n  t.equal(down(0), want: 0)\n}\n\nfn test_after(t: Test) {\n  t.equal(1, want: 1)\n}\n";
    let d = package(
        "test-runaway",
        &[("src/main.agl", src), ("src/main_test.agl", tests)],
    );
    let o = agl_test(&[], &d);
    assert_eq!(code(&o), 1);
    let text = String::from_utf8_lossy(&o.stdout);
    assert!(text.contains("trap StackOverflow"), "{text}");
    assert!(text.contains("ok    app.test_after"), "{text}");
}

/// Runs `agl` with `args` in `at`, with no path argument.
fn agl_in(args: &[&str], at: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_agl"))
        .args(args)
        .current_dir(at)
        .output()
        .expect("run agl")
}

#[test]
fn fix_needs_a_package() {
    let d = dir("fix_no_package");
    std::fs::write(d.join("a.agl"), MESSY).unwrap();
    let o = agl_in(&["fix"], &d);
    assert_eq!(code(&o), 2, "{o:?}");
    assert_eq!(read(&d.join("a.agl")), MESSY);
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("not a package (no agl.toml)"), "{err}");
}

#[test]
fn fix_reports_each_rewritten_file_in_json() {
    let d = dir("fix_json");
    std::fs::write(d.join("agl.toml"), "[package]\nname = \"app\"\n").unwrap();
    std::fs::create_dir_all(d.join("src")).unwrap();
    let f = d.join("src/main.agl");
    std::fs::write(
        &f,
        "module app\n\nimport std.time\n\npub fn one() -> Int { 1 }\n",
    )
    .unwrap();
    std::fs::create_dir_all(d.join("spec")).unwrap();
    let g = d.join("spec/main.spec.agl");
    std::fs::write(&g, "module app.spec\n\nimport std.time\n").unwrap();
    let o = agl_in(&["--json", "fix"], &d);
    assert_eq!(code(&o), 0, "{o:?}");
    assert_eq!(read(&g), "module app.spec\n");
    assert_eq!(read(&f), "module app\n\npub fn one() -> Int { 1 }\n");
    let out = String::from_utf8_lossy(&o.stdout);
    let lines: Vec<serde_json::Value> = out
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(
        lines,
        [
            serde_json::json!({ "file": "spec/main.spec.agl", "action": "fixed" }),
            serde_json::json!({ "file": "src/main.agl", "action": "fixed" }),
        ]
    );
}

fn explain(name: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_agl"))
        .args(["explain", name])
        .output()
        .expect("run agl")
}

#[test]
fn explain_prints_a_name_its_summary_and_whether_it_is_provisional() {
    let o = explain("type-value-mismatch");
    assert_eq!(code(&o), 0, "{o:?}");
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(out.starts_with("type-value-mismatch: "), "{out}");
    assert!(!out.contains("Provisional"), "{out}");

    let o = explain("lex-bom-forbidden");
    assert_eq!(code(&o), 0, "{o:?}");
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(out.starts_with("lex-bom-forbidden: "), "{out}");
    assert!(out.contains("Provisional name"), "{out}");
}

#[test]
fn explain_rejects_an_unknown_name_and_points_an_old_number_at_the_names() {
    for (name, hint) in [
        ("type-value-mismatchx", false),
        ("TYPE-VALUE-MISMATCH", false),
        ("E0200", true),
    ] {
        let o = explain(name);
        assert_eq!(code(&o), 2, "{name}: {o:?}");
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(err.contains("no diagnostic"), "{name}: {err}");
        assert_eq!(
            err.contains("diagnostics are named now"),
            hint,
            "{name}: {err}"
        );
    }
}

/// A package `app` in a fresh directory whose root module is `main`.
fn run_package(name: &str, main: &str) -> PathBuf {
    let d = dir(name);
    std::fs::write(
        d.join("agl.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2027\"\n",
    )
    .unwrap();
    std::fs::create_dir_all(d.join("src")).unwrap();
    std::fs::write(d.join("src/main.agl"), main).unwrap();
    d
}

fn agl_run(d: &Path, extra: &[&str]) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_agl"));
    cmd.args(extra)
        .arg("run")
        .current_dir(d)
        .stdin(std::process::Stdio::null());
    cmd
}

/// AR-9: a set environment variable whose value is not UTF-8 stops the
/// run with a report naming it, never `None`.
#[cfg(unix)]
#[test]
fn run_stops_on_an_environment_value_that_is_not_utf8() {
    use std::os::unix::ffi::OsStrExt as _;
    let d = run_package(
        "run_env_not_utf8",
        "module app\n\npub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {\n  match io.env.get(\"AGL_RUN_BAD\") {\n    Some(v) => io.console.print(f\"set: {v}\")?,\n    None => io.console.print(\"unset\")?,\n  }\n  return Ok(())\n}\n",
    );
    let o = agl_run(&d, &[])
        .env("AGL_RUN_BAD", std::ffi::OsStr::from_bytes(b"a\xffb"))
        .output()
        .expect("run agl");
    assert_eq!(code(&o), 2, "{o:?}");
    assert_eq!(String::from_utf8_lossy(&o.stdout), "");
    assert_eq!(
        String::from_utf8_lossy(&o.stderr),
        "agl: environment variable `AGL_RUN_BAD` is not UTF-8\n"
    );
}

/// AR-10: a `print` to a closed standard output stops the run, status 2,
/// rather than returning `Ok` to a loop that prints for ever.
#[test]
fn run_stops_when_standard_output_closes() {
    let d = run_package(
        "run_stdout_closed",
        "module app\n\npub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {\n  while args.len() == 0 {\n    io.console.print(\"y\")?\n  }\n  return Ok(())\n}\n",
    );
    let mut child = agl_run(&d, &[])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("run agl");
    drop(child.stdout.take());
    let o = child.wait_with_output().expect("wait for agl");
    assert_eq!(
        String::from_utf8_lossy(&o.stderr),
        "agl: standard output closed\n"
    );
    assert_eq!(code(&o), 2, "{o:?}");
}

/// AR-12: under `--json` a package that does not check prints its
/// diagnostics as §14 JSON, one object a line, and runs nothing.
#[test]
fn run_json_prints_check_diagnostics_as_json() {
    let case =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/agl-run/1004-fails-check");
    let o = agl_run(&case, &["--json"]).output().expect("run agl");
    assert_eq!(code(&o), 1, "{o:?}");
    let out = String::from_utf8_lossy(&o.stdout);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 1, "{out}");
    let v: serde_json::Value = serde_json::from_str(lines[0]).expect("a JSON diagnostic");
    assert_eq!(v["code"], "type-value-mismatch", "{out}");
    assert!(!out.contains("ran"), "{out}");
}

/// IMP-18 on the host's clock: a `within` body that is busy and only
/// calls `checkpoint` sees its deadline pass, and `within` gives
/// `TimedOut`.
#[test]
fn run_times_out_a_busy_within_body_on_the_wall_clock() {
    let d = run_package(
        "run_within_busy",
        "module app\n\nimport std.time\n\nfn spin(io: Io) -> Int {\n  var n = 0\n  var going = true\n  while going {\n    match io.checkpoint() {\n      Ok(()) => {\n        n = n + 1\n      },\n      Err(_) => {\n        going = false\n      },\n    }\n  }\n  return n\n}\n\npub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {\n  match io.within(time.ms(30), spin) {\n    Finished(_) => io.console.print(\"finished\")?,\n    TimedOut => io.console.print(\"timed out\")?,\n  }\n  return Ok(())\n}\n",
    );
    let o = agl_run(&d, &[]).output().expect("run agl");
    assert_eq!(String::from_utf8_lossy(&o.stderr), "");
    assert_eq!(String::from_utf8_lossy(&o.stdout), "timed out\n");
    assert_eq!(code(&o), 0, "{o:?}");
}

/// IMP-18 with no I/O point at all: a body that returns after its
/// deadline passed on the host's clock gives `TimedOut`, its value
/// discarded.
#[test]
fn run_times_out_a_body_that_returns_after_its_deadline() {
    let d = run_package(
        "run_within_pure",
        "module app\n\nimport std.time\n\nfn quick(io: Io) -> Int { 42 }\n\npub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {\n  match io.within(time.ns(1), quick) {\n    Finished(n) => io.console.print(f\"finished {n}\")?,\n    TimedOut => io.console.print(\"timed out\")?,\n  }\n  return Ok(())\n}\n",
    );
    let o = agl_run(&d, &[]).output().expect("run agl");
    assert_eq!(String::from_utf8_lossy(&o.stderr), "");
    assert_eq!(String::from_utf8_lossy(&o.stdout), "timed out\n");
    assert_eq!(code(&o), 0, "{o:?}");
}

/// IMP-18, the other side: a body that returns well before its deadline
/// gives `Finished` with its value, and the run does not wait out the
/// unused deadline.
#[test]
fn run_finishes_a_quick_within_body_without_waiting_for_its_deadline() {
    let d = run_package(
        "run_within_quick",
        "module app\n\nimport std.time\n\nfn quick(io: Io) -> Int { 42 }\n\npub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {\n  match io.within(time.ms(5000), quick) {\n    Finished(n) => io.console.print(f\"finished {n}\")?,\n    TimedOut => io.console.print(\"timed out\")?,\n  }\n  return Ok(())\n}\n",
    );
    let started = std::time::Instant::now();
    let o = agl_run(&d, &[]).output().expect("run agl");
    assert!(
        started.elapsed() < std::time::Duration::from_millis(4000),
        "{o:?}"
    );
    assert_eq!(String::from_utf8_lossy(&o.stderr), "");
    assert_eq!(String::from_utf8_lossy(&o.stdout), "finished 42\n");
    assert_eq!(code(&o), 0, "{o:?}");
}

/// AR-9, the argument half: an argument after `--` that is not UTF-8 is
/// a usage error from the argument parser, and `main` never runs.
#[cfg(unix)]
#[test]
fn run_rejects_an_argument_that_is_not_utf8() {
    use std::os::unix::ffi::OsStrExt as _;
    let d = run_package(
        "run_arg_not_utf8",
        "module app\n\npub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {\n  io.console.print(\"ran\")?\n  return Ok(())\n}\n",
    );
    let o = agl_run(&d, &[])
        .arg("--")
        .arg(std::ffi::OsStr::from_bytes(b"\xff"))
        .output()
        .expect("run agl");
    assert_eq!(code(&o), 2, "{o:?}");
    assert_eq!(String::from_utf8_lossy(&o.stdout), "");
    assert!(
        String::from_utf8_lossy(&o.stderr).contains("UTF-8"),
        "{o:?}"
    );
}

/// `Env.platform` under `agl run` is the host's, not the simulated
/// Linux on X64.
#[test]
fn run_reports_the_host_platform() {
    let d = run_package(
        "run_platform",
        "module app\n\nimport std.env\n\npub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {\n  let p = io.env.platform()\n  let os = match p.os {\n    env.Linux => \"linux\",\n    env.MacOs => \"macos\",\n    env.Windows => \"windows\",\n  }\n  let arch = match p.arch {\n    env.X64 => \"x86_64\",\n    env.Arm64 => \"aarch64\",\n  }\n  io.console.print(f\"{os} {arch}\")?\n  return Ok(())\n}\n",
    );
    let o = agl_run(&d, &[]).output().expect("run agl");
    assert_eq!(String::from_utf8_lossy(&o.stderr), "");
    assert_eq!(
        String::from_utf8_lossy(&o.stdout),
        format!("{} {}\n", std::env::consts::OS, std::env::consts::ARCH)
    );
    assert_eq!(code(&o), 0, "{o:?}");
}

fn guide_cmd(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_agl"))
        .args(args)
        .output()
        .expect("run agl")
}

#[test]
fn guide_prints_the_source_without_its_comments() {
    let o = guide_cmd(&["guide"]);
    assert_eq!(code(&o), 0, "{o:?}");
    let out = String::from_utf8(o.stdout).expect("utf-8");
    assert_eq!(out, guide::strip(guide::SOURCE));
    assert!(!out.contains("<!--"));
}

#[test]
fn guide_json_is_one_line_of_sections_in_order() {
    let o = guide_cmd(&["--json", "guide"]);
    assert_eq!(code(&o), 0, "{o:?}");
    let out = String::from_utf8(o.stdout).expect("utf-8");
    assert_eq!(out.lines().count(), 1, "{out}");
    let v: serde_json::Value = serde_json::from_str(&out).expect("json");
    let want = guide::split(&guide::strip(guide::SOURCE)).expect("split");
    assert_eq!(v["title"], want.title.as_str());
    let sections = v["sections"].as_array().expect("sections");
    let ids: Vec<&str> = sections
        .iter()
        .map(|s| s["id"].as_str().expect("id"))
        .collect();
    let want_ids: Vec<&str> = want.sections.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, want_ids);
    for (s, w) in sections.iter().zip(&want.sections) {
        assert_eq!(s["title"], w.title.as_str());
        assert_eq!(s["body"], w.body.as_str());
    }
}

#[test]
fn guide_with_an_argument_is_a_usage_error() {
    let o = guide_cmd(&["guide", "extra"]);
    assert_eq!(code(&o), 2, "{o:?}");
    assert!(o.stdout.is_empty());
}
