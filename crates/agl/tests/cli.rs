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

/// The package at `d` with `src/main.agl` written `before`: `agl fmt`
/// keeps `kept`, a rewrite of the code, and `agl check` reports it; `agl
/// fix` writes `after`, which checks clean (spec section 14, D-62).
fn fix_not_fmt(d: &Path, before: &str, kept: &str, after: &str) {
    if !d.join("agl.toml").is_file() {
        std::fs::write(d.join("agl.toml"), "[package]\nname = \"app\"\n").unwrap();
    }
    std::fs::create_dir_all(d.join("src")).unwrap();
    let f = d.join("src/main.agl");
    std::fs::write(&f, before).unwrap();
    let o = agl(&["fmt"], &f);
    assert_eq!(code(&o), 0, "{o:?}");
    assert!(read(&f).contains(kept), "{}", read(&f));
    assert_eq!(code(&agl(&["check"], d)), 1);
    let o = agl_in(&["fix"], d);
    assert_eq!(code(&o), 0, "{o:?}");
    assert_eq!(read(&f), after);
    let o = agl(&["check"], d);
    assert_eq!(code(&o), 0, "{o:?}");
}

/// A conversion to the type its value already has is `agl fix`'s to
/// remove, not `agl fmt`'s: nested ones, and one whose argument keeps its
/// parentheses. A conversion that changes the type stays.
#[test]
fn test_fix_not_fmt_removes_a_conversion_to_the_same_type() {
    let before = "module app\n\nfn f(x: Int16; y: Int16) -> Int {\n  let a = Int16(Int16(x))\n  let b = Int16(a - y).wrapping_add(y)\n  return Int(b)\n}\n";
    let after = "module app\n\nfn f(x: Int16; y: Int16) -> Int {\n  let a = x\n  let b = (a - y).wrapping_add(y)\n  return Int(b)\n}\n";
    fix_not_fmt(&dir("fmt_conversion"), before, "Int16(Int16(x))", after);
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

/// `agl fix` judges a conversion as `agl check` does, with the package's
/// dependencies loaded (design 62).
#[test]
fn test_fix_not_fmt_removes_a_conversion_of_a_dependency_call() {
    let d = dir("fmt_conversion_dependency");
    let before = "module app\n\nimport b\n\nfn f() -> Int {\n  Int(b.one())\n}\n";
    let after = "module app\n\nimport b\n\nfn f() -> Int {\n  b.one()\n}\n";
    package_with_dependency(&d, before);
    fix_not_fmt(&d, before, "Int(b.one())", after);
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

/// A comment inside the parentheses keeps them: only the type name goes.
#[test]
fn test_fix_keeps_a_comment_inside_a_conversion() {
    let before = "module app\n\nfn f(x: Int16) -> Int16 {\n  let a = Int16( // keep me\n    x)\n  return a\n}\n";
    let after = "module app\n\nfn f(x: Int16) -> Int16 {\n  let a = ( // keep me\n    x\n  )\n  return a\n}\n";
    fix_not_fmt(&dir("fmt_conversion_comment"), before, "Int16(", after);
}

/// Nested conversions of a literal go, the type moving onto a binding that
/// has none: the package then checks clean.
#[test]
fn test_fix_removes_nested_literal_conversions() {
    let before = "module app\n\nfn a() -> Int32 {\n  let x: Int32 = Int32(Int32(3))\n  let y = Int32(Int32(4))\n  return x + y\n}\n";
    let after = "module app\n\nfn a() -> Int32 {\n  let x: Int32 = 3\n  let y: Int32 = 4\n  return x + y\n}\n";
    fix_not_fmt(
        &dir("fmt_conversion_nested_literal"),
        before,
        "Int32(Int32(4))",
        after,
    );
}

/// A literal conversion inside a doc-comment example goes as it would in
/// code, with the example's layout (design 428, F-29).
#[test]
fn test_fix_removes_a_literal_conversion_inside_an_example() {
    let d = dir("fmt_conversion_in_example");
    std::fs::write(
        d.join("agl.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2027\"\n",
    )
    .unwrap();
    let doc = |line: &str| {
        format!(
            "module app\n\n/// Three.\n///\n/// ```\n/// {line}\n/// t.equal(x, want: three())\n\
             /// ```\npub fn three() -> Int32 {{ 3 }}\n"
        )
    };
    fix_not_fmt(
        &d,
        &doc("let x = Int32(3)"),
        "Int32(3)",
        &doc("let x: Int32 = 3"),
    );
}

/// A line comment before the `)` of a conversion keeps the parentheses
/// (CV-F).
#[test]
fn test_fix_removes_a_conversion_with_a_comment_before_its_close() {
    let d = dir("fmt_conversion_comment_close");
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
        fix_not_fmt(&d, &before, "Int16(", &after);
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

fn oracle_diff(rev: &str, at: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_agl"))
        .args(["oracle-diff", rev])
        .current_dir(at)
        // The scratch directory is inside this project's own repository.
        .env("GIT_CEILING_DIRECTORIES", env!("CARGO_TARGET_TMPDIR"))
        .output()
        .expect("run agl")
}

/// `agl oracle-diff` in a package below the repository root names its files
/// from the package, leaves the rest of the repository out, and reads a
/// path dependency at the revision too: the clause is the same in both, and
/// the constant of the dependency is not (design 1092).
#[test]
fn oracle_diff_in_a_package_below_the_repository_root() {
    let repo = dir("oracle_nested");
    let (d, lib) = (repo.join("pkgs/app"), repo.join("pkgs/lib"));
    std::fs::create_dir_all(d.join("src")).unwrap();
    std::fs::create_dir_all(lib.join("src")).unwrap();
    std::fs::write(
        d.join("agl.toml"),
        "[package]\nname = \"app\"\n\n[dependencies]\nlib = { path = \"../lib\" }\n",
    )
    .unwrap();
    std::fs::write(
        d.join("src/main.agl"),
        "module app\n\nimport lib\n\npub fn half(n: Int) -> Int\n  ensures result <= lib.limit || n > 9\n{\n  n / 2\n}\n",
    )
    .unwrap();
    std::fs::write(lib.join("agl.toml"), "[package]\nname = \"lib\"\n").unwrap();
    let limit = |n: u32| {
        let text = format!("module lib\n\npub let limit: Int = {n}\n");
        std::fs::write(lib.join("src/main.agl"), text).unwrap();
    };
    limit(5);
    git(&repo, &["init", "-q"]);
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "one"]);
    let clean = oracle_diff("HEAD", &d);
    assert_eq!(
        (code(&clean), stdout(&clean).as_str()),
        (0, ""),
        "{clean:?}"
    );

    limit(50);
    std::fs::write(repo.join("agl.toml"), "").unwrap();
    std::fs::create_dir_all(d.join("spec")).unwrap();
    std::fs::write(d.join("spec/é.txt"), "").unwrap();
    let o = oracle_diff("HEAD", &d);
    assert_eq!(code(&o), 1, "{o:?}");
    assert_eq!(
        stdout(&o),
        "protected spec/é.txt: added\n\
         src/main.agl:6:3 app.half: ensures changed\n\
         \x20 before: ensures result <= lib.limit || n > 9, where limit = 5\n\
         \x20 after:  ensures result <= lib.limit || n > 9, where limit = 50\n\
         2 to approve: 1 protected path, 1 loosened safeguard\n"
    );
}

/// Writes each file of `files`, by its path below `at`.
fn write_all(at: &Path, files: &[(&str, &str)]) {
    for (path, text) in files {
        let path = at.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
}

fn commit_all(repo: &Path) {
    git(repo, &["init", "-q"]);
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-q", "-m", "one"]);
}

/// A source, or a whole `spec/`, that is a symbolic link is read at the
/// revision as it is in the working tree; a link that leaves the
/// repository is a usage error that names it (design 1092).
#[cfg(unix)]
#[test]
fn oracle_diff_follows_symbolic_links() {
    use std::os::unix::fs::symlink;
    let repo = dir("oracle_links");
    let module = |bound: &str| {
        format!(
            "module app.x\n\npub fn f(n: Int) -> Int\n  ensures result >= {bound}\n{{\n  n\n}}\n"
        )
    };
    let spec = "module app.spec\n\nfn test_a(t: Test) {\n  t.equal(1, want: 1)\n}\n";
    write_all(
        &repo,
        &[
            ("app/agl.toml", "[package]\nname = \"app\"\n"),
            ("app/src/main.agl", "module app\n"),
            ("shared/x.agl", &module("n")),
            ("specs/a.spec.agl", spec),
        ],
    );
    let app = repo.join("app");
    std::fs::create_dir_all(app.join("src/x")).unwrap();
    symlink("../../../shared/x.agl", app.join("src/x/x.agl")).unwrap();
    symlink("../specs", app.join("spec")).unwrap();
    commit_all(&repo);
    let clean = oracle_diff("HEAD", &app);
    assert_eq!(
        (code(&clean), stdout(&clean).as_str()),
        (0, ""),
        "{clean:?}"
    );

    std::fs::write(repo.join("shared/x.agl"), module("n - 1")).unwrap();
    std::fs::write(
        repo.join("specs/a.spec.agl"),
        spec.replace("t.equal(1, want: 1)", "let _ = t"),
    )
    .unwrap();
    let o = oracle_diff("HEAD", &app);
    assert_eq!(
        stdout(&o),
        "spec/a.spec.agl:3:4 app.spec.test_a: test check removed\n\
         \x20 before: t.equal(1, want: 1)\n\
         src/x/x.agl:4:3 app.x.f: ensures changed\n\
         \x20 before: ensures result >= n\n\
         \x20 after:  ensures result >= n - 1\n\
         2 to approve: 2 loosened safeguards\n",
        "{o:?}"
    );

    std::fs::remove_file(app.join("src/x/x.agl")).unwrap();
    symlink("../../../../x.agl", app.join("src/x/x.agl")).unwrap();
    git(&repo, &["commit", "-q", "-a", "-m", "two"]);
    std::fs::remove_file(app.join("src/x/x.agl")).unwrap();
    let o = oracle_diff("HEAD", &app);
    assert_eq!((code(&o), stdout(&o).as_str()), (2, ""), "{o:?}");
    assert!(
        stderr(&o).starts_with("agl: cannot read `app/src/x/x.agl` at `HEAD`: "),
        "{o:?}"
    );
}

/// A path dependency that the revision does not hold cannot be compared,
/// which is a usage error that names it; one outside the repository is read
/// from the disk for both sides (design 1092).
#[test]
fn oracle_diff_of_a_dependency_that_is_not_in_the_revision() {
    let at = dir("oracle_dependency");
    let manifest = |lib: &str| {
        format!("[package]\nname = \"app\"\n\n[dependencies]\nlib = {{ path = \"{lib}\" }}\n")
    };
    let main = "module app\n\nimport lib\n\npub fn f(n: Int) -> Int\n  ensures result <= lib.top || n > 9\n{\n  n\n}\n";
    let lib = |top: u32| format!("module lib\n\npub let top: Int = {top}\n");
    let named = "[package]\nname = \"lib\"\n";
    let (ignored, outside) = (at.join("ignored"), at.join("outside/app"));
    write_all(
        &at,
        &[
            ("ignored/agl.toml", &manifest("vendor/lib")),
            ("ignored/.gitignore", "vendor/\n"),
            ("ignored/src/main.agl", main),
            ("ignored/vendor/lib/agl.toml", named),
            ("ignored/vendor/lib/src/main.agl", &lib(9)),
            ("outside/app/agl.toml", &manifest("../lib")),
            ("outside/app/src/main.agl", main),
            ("outside/lib/agl.toml", named),
            ("outside/lib/src/main.agl", &lib(9)),
        ],
    );
    commit_all(&ignored);
    let o = oracle_diff("HEAD", &ignored);
    assert_eq!((code(&o), stdout(&o).as_str()), (2, ""), "{o:?}");
    assert!(
        stderr(&o).starts_with("agl: the dependency at `vendor/lib` has no files at `HEAD`"),
        "{o:?}"
    );

    commit_all(&outside);
    std::fs::write(at.join("outside/lib/src/main.agl"), lib(99)).unwrap();
    let o = oracle_diff("HEAD", &outside);
    assert_eq!((code(&o), stdout(&o).as_str()), (0, ""), "{o:?}");
}

/// A new file at a protected path is listed though git ignores it, and a
/// pattern's `[` is itself (design 1092).
#[test]
fn oracle_diff_lists_a_protected_file_that_git_ignores() {
    let d = dir("oracle_ignored");
    write_all(
        &d,
        &[
            (
                "agl.toml",
                "[package]\nname = \"app\"\n\n[protect]\npaths = [\"data/[a].txt\", \"../up\"]\n",
            ),
            (".gitignore", "*.txt\n*.agl\n"),
        ],
    );
    std::fs::create_dir_all(d.join("src")).unwrap();
    std::fs::write(d.join("src/main.agl"), "module app\n").unwrap();
    git(&d, &["init", "-q"]);
    git(&d, &["add", "-f", "agl.toml", ".gitignore", "src/main.agl"]);
    git(&d, &["commit", "-q", "-m", "one"]);
    write_all(
        &d,
        &[
            ("data/[a].txt", ""),
            ("data/a.txt", ""),
            ("spec/in/b.txt", ""),
        ],
    );
    let o = oracle_diff("HEAD", &d);
    assert_eq!(
        stdout(&o),
        "protected data/[a].txt: added\n\
         protected spec/in/b.txt: added\n\
         2 to approve: 2 protected paths\n",
        "{o:?}"
    );
}

/// Without a repository there is no revision: a usage error, as is a
/// revision that reads as an option.
#[test]
fn oracle_diff_needs_a_repository_and_a_revision() {
    let d = dir("oracle_no_repository");
    std::fs::create_dir_all(d.join("src")).unwrap();
    std::fs::write(d.join("agl.toml"), "[package]\nname = \"app\"\n").unwrap();
    std::fs::write(d.join("src/main.agl"), API_PKG).unwrap();
    let o = oracle_diff("HEAD", &d);
    assert_eq!((code(&o), stdout(&o).as_str()), (2, ""), "{o:?}");
    assert!(stderr(&o).contains("not a git repository"), "{o:?}");

    git(&d, &["init", "-q"]);
    let o = oracle_diff("HEAD", &d);
    assert_eq!(stderr(&o), "agl: unknown revision `HEAD`\n");
    let o = Command::new(env!("CARGO_BIN_EXE_agl"))
        .args(["oracle-diff", "--", "--all"])
        .current_dir(&d)
        .output()
        .expect("run agl");
    assert_eq!(code(&o), 2, "{o:?}");
    assert_eq!(stderr(&o), "agl: unknown revision `--all`\n");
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
                "module app\n\n@trusted_pure\nforeign fn bound(size: Int) -> Int = \"bound\"\n\npub fn spin() {\n  for {}\n}\n\npub fn twice(n: Int) -> Int {\n  bound(n) * 2\n}\n",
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

/// A package that cannot be read stops the command, which says why.
#[test]
fn fix_says_why_it_cannot_read_the_package() {
    let d = dir("fix_no_source");
    std::fs::write(d.join("agl.toml"), "[package]\nname = \"app\"\n").unwrap();
    let o = agl_in(&["fix"], &d);
    assert_eq!(code(&o), 2, "{o:?}");
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.starts_with("agl: no .agl files under "), "{err}");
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
fn explain_prints_a_topic_of_the_guide() {
    let want = guide::topics().expect("topics");
    let topic = want.iter().find(|t| t.id == "strings").expect("strings");
    let o = explain("strings");
    assert_eq!(code(&o), 0, "{o:?}");
    let out = String::from_utf8(o.stdout).expect("utf-8");
    assert_eq!(out, format!("# strings\n\n{}\n", topic.body));

    let o = guide_cmd(&["--json", "explain", "strings"]);
    assert_eq!(code(&o), 0, "{o:?}");
    let out = String::from_utf8(o.stdout).expect("utf-8");
    assert_eq!(out.lines().count(), 1, "{out}");
    let v: serde_json::Value = serde_json::from_str(&out).expect("json");
    assert_eq!(
        v,
        serde_json::json!({ "topic": "strings", "body": topic.body })
    );
}

#[test]
fn explain_lists_the_topics_for_an_unknown_name() {
    let o = explain("string");
    assert_eq!(code(&o), 2, "{o:?}");
    assert!(o.stdout.is_empty());
    let err = String::from_utf8(o.stderr).expect("utf-8");
    assert!(err.contains("agl: topics: strings, lists, "), "{err}");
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
        "module app\n\nimport std.time\n\nfn spin(io: Io) -> Int {\n  var n = 0\n  var going = true\n  while going {\n    match io.checkpoint() {\n      Ok(()) => {\n        n = n + 1\n      },\n      Err(Cancelled) => {\n        going = false\n      },\n    }\n  }\n  return n\n}\n\npub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {\n  match io.within(time.ms(30), spin) {\n    Finished(_) => io.console.print(\"finished\")?,\n    TimedOut => io.console.print(\"timed out\")?,\n  }\n  return Ok(())\n}\n",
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

/// `agl build` with `args`, run in package `d`.
fn agl_build(args: &[&str], d: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_agl"))
        .arg("build")
        .args(args)
        .current_dir(d)
        .output()
        .expect("run agl")
}

const BUILD_MAIN: &str = "module app\n\npub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {\n  io.console.print(\"built\")?\n  return Ok(())\n}\n";

/// `--json` prints a release's refusal as it prints any diagnostic, and the
/// refusal is the release's alone: `agl check` and a plain build that reuse
/// what the release kept do not repeat it, nor does a release that reuses
/// what they kept lose it. The package is large enough to keep results.
#[test]
fn build_release_refuses_todo_and_writes_nothing() {
    let d = large_package("build-release");
    let todo =
        format!("{BUILD_MAIN}\nfn later() -> Int {{ todo }}\n\nfn one() -> Int {{\n  f1(0)\n}}\n");
    std::fs::write(d.join("src/main.agl"), todo).expect("write");
    let cache = dir("build-release-kept");
    let agl = |args: &[&str]| agl_keeping(args, &d, &cache);
    let o = agl(&["build", "--release", "--json"]);
    assert_eq!(code(&o), 1, "{o:?}");
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).expect("one JSON object");
    assert_eq!(v["code"], "call-release-todo-forbidden", "{v}");
    assert!(!d.join("target").exists());
    assert_eq!(names(&cache).len(), 1, "kept: {:?}", names(&cache));
    for args in [&["check"][..], &["build"]] {
        let o = agl(args);
        assert_eq!(code(&o), 0, "{args:?}: {o:?}");
    }
    let o = agl(&["build", "--release"]);
    assert_eq!(code(&o), 1, "after a clean check and build: {o:?}");
}

/// `agl build -o out/prog` with `AGL_CLANG=clang` and a fresh `TMPDIR`:
/// status 2, an internal error, nothing at `-o`, the temporary directory
/// gone.
fn build_with_broken_clang(name: &str, clang: &str) {
    let d = package(name, &[("src/main.agl", BUILD_MAIN)]);
    let tmp = d.join("tmp");
    std::fs::create_dir_all(&tmp).unwrap();
    let o = Command::new(env!("CARGO_BIN_EXE_agl"))
        .args(["build", "-o", "out/prog"])
        .current_dir(&d)
        .env("AGL_CLANG", clang)
        .env("TMPDIR", &tmp)
        .output()
        .expect("run agl");
    assert_eq!(code(&o), 2, "{o:?}");
    assert!(
        String::from_utf8_lossy(&o.stderr).starts_with("agl: internal error: "),
        "{o:?}"
    );
    assert!(!d.join("out").exists(), "nothing is written at -o");
    assert!(names(&tmp).is_empty(), "left behind: {:?}", names(&tmp));
}

#[test]
fn build_without_clang_writes_nothing() {
    build_with_broken_clang("build-no-clang", "/nonexistent/clang");
}

#[test]
fn build_with_a_failing_clang_writes_nothing() {
    build_with_broken_clang("build-clang-fails", "false");
}

/// Builds the package at `root` with `flags` into `out` through a clang that
/// keeps, in `out`, its arguments (`args`) and the module it was given
/// (`prog.ll`).
#[cfg(unix)]
fn build_seen(root: &Path, out: &Path, flags: &[&str]) {
    use std::os::unix::fs::PermissionsExt;
    let cc = out.join("cc");
    std::fs::write(
        &cc,
        "#!/bin/sh\nprintf '%s\\n' \"$@\" >\"$SEEN/args\"\nfor a; do case $a in *.ll) cp \"$a\" \"$SEEN/prog.ll\" ;; esac; done\nexec \"$REAL_CLANG\" \"$@\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&cc, std::fs::Permissions::from_mode(0o755)).unwrap();
    let real = std::env::var("AGL_CLANG").unwrap_or_else(|_| "clang".into());
    let o = Command::new(env!("CARGO_BIN_EXE_agl"))
        .arg("build")
        .arg("-o")
        .arg(out.join("prog"))
        .args(flags)
        .current_dir(root)
        .env("AGL_CLANG", &cc)
        .env("REAL_CLANG", real)
        .env("SEEN", out)
        .output()
        .expect("run agl");
    assert_eq!(code(&o), 0, "{o:?}");
}

/// A plain `agl build` optimises with clang's `-O1` (BK-118), and one with
/// `--release` with `-O2` less jump threading (BK-140) and its functions
/// aligned (BK-143). Both give clang the same module for this program, which
/// has no clause to leave out.
#[cfg(unix)]
#[test]
fn build_compiles_the_program_with_optimisation() {
    let d = package("build-optimised", &[("src/main.agl", BUILD_MAIN)]);
    let mut modules = Vec::new();
    for (flags, level) in [(&[][..], "-O1"), (&["--release"], "-O2")] {
        build_seen(&d, &d, flags);
        let args = read(&d.join("args"));
        let levels: Vec<&str> = args.lines().filter(|a| a.starts_with("-O")).collect();
        assert_eq!(levels, [level], "{args}");
        for option in ["-jump-threading-threshold=0", "-align-all-functions=6"] {
            let passed = args.contains(&format!("-mllvm\n{option}\n"));
            assert_eq!(passed, level == "-O2", "{args}");
        }
        modules.push(read(&d.join("prog.ll")));
    }
    assert!(modules[0] == modules[1], "the modules differ");
}

/// BK-117: a call that has room for its frame does not test the `calls`
/// limit a second time. Every call would pay for that test, and clang counts
/// its cost against inlining the function that makes the call.
#[cfg(unix)]
#[test]
fn a_call_with_room_tests_the_limit_once() {
    let main = "module app\n\nfn fib(n: Int) -> Int {\n  if n < 2 {\n    return n\n  }\n  return fib(n - 1) + fib(n - 2)\n}\n\npub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {\n  io.console.print(f\"{fib(args.len())}\")?\n  return Ok(())\n}\n";
    let d = package("build-one-limit-test", &[("src/main.agl", main)]);
    build_seen(&d, &d, &["--release"]);
    let args = read(&d.join("args"));
    let level = args.lines().take_while(|a| *a != "-w");
    let clang = std::env::var("AGL_CLANG").unwrap_or_else(|_| "clang".into());
    let o = Command::new(clang)
        .args(level)
        .args(["-w", "-S", "-emit-llvm", "-o", "-"])
        .arg(d.join("prog.ll"))
        .output()
        .expect("run clang");
    assert!(o.status.success(), "{o:?}");
    let module = String::from_utf8(o.stdout).unwrap();
    let fib: Vec<&str> = (module.lines())
        .skip_while(|l| !(l.starts_with("define ") && l.contains(" @f0(")))
        .take_while(|l| *l != "}")
        .collect();
    let count = |what: &str| fib.iter().filter(|l| l.contains(what)).count();
    let fib = fib.join("\n");
    // Apple's clang moves each `cold` call into a function of its own.
    let slow = count("call i1 @agl_rt_push(") + count("call void @f0.cold.");
    assert_eq!(slow, 2, "{fib}");
    // `n < 2`, and the room for each of the two calls.
    assert_eq!(count(" = icmp "), 3, "{fib}");
    assert_eq!(count(" = select "), 0, "{fib}");
}

/// BK-144: the runtime calls that are rare in every program are `cold` where
/// the module makes them, so that LLVM moves them out of the way of the code
/// around them. Their declarations are not: a task's body opens its frame with
/// `agl_rt_push` each time, and LLVM would take the whole body for rare.
#[cfg(unix)]
#[test]
fn a_rare_call_is_cold_and_its_function_is_not() {
    let main = "module app\n\nlet start: Int = 40\n\nfn fib(n: Int) -> Int {\n  if n < 2 {\n    return n\n  }\n  return fib(n - 1) + fib(n - 2)\n}\n\npub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {\n  io.console.print(f\"{fib(start + args.len())}\")?\n  return Ok(())\n}\n";
    let d = package("build-cold-calls", &[("src/main.agl", main)]);
    build_seen(&d, &d, &["--release"]);
    let module = read(&d.join("prog.ll"));
    let body = |module: &str, name: &str| -> String {
        (module.lines())
            .skip_while(|l| !(l.starts_with("define ") && l.contains(&format!(" @{name}("))))
            .take_while(|l| *l != "}")
            .fold(String::new(), |all, l| all + l + "\n")
    };
    for (function, call) in [
        ("agl_push", "call i1 @agl_rt_push(i32 %site)"),
        ("c0", "call ptr @agl_rt_const_open(ptr @cd0)"),
    ] {
        let body = body(&module, function);
        let line = body.lines().find(|l| l.contains(call));
        assert!(line.is_some_and(|l| l.ends_with(" cold")), "{body}");
    }
    let clang = std::env::var("AGL_CLANG").unwrap_or_else(|_| "clang".into());
    let o = Command::new(clang)
        .args(["-O2", "-w", "-S", "-emit-llvm", "-o", "-"])
        .arg(d.join("prog.ll"))
        .output()
        .expect("run clang");
    assert!(o.status.success(), "{o:?}");
    let module = String::from_utf8(o.stdout).unwrap();
    // `main` opens its frame with `agl_rt_push` too. LLVM names a function's
    // attributes by a group, `#n`.
    let main = body(&module, "agl_program_main");
    let group = (main.lines().next().unwrap_or_default())
        .split_whitespace()
        .find(|w| w.starts_with('#'))
        .expect("the attributes of `agl_program_main`");
    let attributes = (module.lines())
        .find(|l| l.starts_with(&format!("attributes {group} = ")))
        .expect("the group");
    assert!(
        !attributes.split_whitespace().any(|w| w == "cold"),
        "{attributes}"
    );
}

/// BK-143: each function of a release, the program's and the runtime's, starts
/// at a multiple of 64 bytes, so that code added elsewhere does not move it
/// within its cache lines.
#[cfg(unix)]
#[test]
fn build_release_starts_each_function_on_a_cache_line() {
    let main = "module app\n\nfn fib(n: Int) -> Int {\n  if n < 2 {\n    return n\n  }\n  return fib(n - 1) + fib(n - 2)\n}\n\npub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {\n  io.console.print(f\"{fib(args.len())}\")?\n  return Ok(())\n}\n";
    let d = package("build-aligned", &[("src/main.agl", main)]);
    build_seen(&d, &d, &["--release"]);
    let o = Command::new("nm")
        .arg(d.join("prog"))
        .output()
        .expect("run nm");
    assert!(o.status.success(), "{o:?}");
    let symbols = String::from_utf8(o.stdout).unwrap();
    // `<address> T <name>`; Mach-O puts a `_` before each name.
    let functions: Vec<(&str, u64)> = (symbols.lines())
        .filter_map(|l| {
            let [at, kind, name] = l.split_whitespace().collect::<Vec<_>>()[..] else {
                return None;
            };
            let name = name.trim_start_matches('_');
            let ours = name == "f0" || name.starts_with("agl_rt_");
            (kind.eq_ignore_ascii_case("t") && ours)
                .then(|| (name, u64::from_str_radix(at, 16).unwrap()))
        })
        .collect();
    for name in ["f0", "agl_rt_push", "agl_rt_alloc"] {
        assert!(functions.iter().any(|f| f.0 == name), "{name}: {symbols}");
    }
    let off: Vec<_> = functions.iter().filter(|f| f.1 % 64 != 0).collect();
    assert!(off.is_empty(), "{off:x?}");
}

/// BK-140, BK-143: a clang without one of LLVM's options builds a release
/// without that one and keeps the other, and one that fails for another reason
/// is not run again.
#[cfg(unix)]
#[test]
fn build_release_does_without_an_option_clang_refuses() {
    use std::os::unix::fs::PermissionsExt;
    let d = package("build-refused-option", &[("src/main.agl", BUILD_MAIN)]);
    let cc = d.join("cc");
    let real = std::env::var("AGL_CLANG").unwrap_or_else(|_| "clang".into());
    // The status, and the options of each run of a clang that says what LLVM
    // does of each option it was given that `unknown`, a shell pattern, matches.
    let build = |unknown: &str, broken: &str| {
        std::fs::write(
            &cc,
            format!(
                "#!/bin/sh\nall= bad=\nfor a; do case $a in -mllvm) ;; -w) break ;; *) all=\"$all $a\" ;; esac\ncase $a in {unknown}) bad=1; echo \"clang (LLVM option parsing): Unknown command line argument '$a'.\" >&2 ;; esac; done\necho \"$all\" >>\"$SEEN\"\n[ -z \"$bad\" ] || exit 1\n{broken}\nexec \"$REAL_CLANG\" \"$@\"\n"
            ),
        )
        .unwrap();
        std::fs::set_permissions(&cc, std::fs::Permissions::from_mode(0o755)).unwrap();
        let seen = d.join("seen");
        let _ = std::fs::remove_file(&seen);
        let o = Command::new(env!("CARGO_BIN_EXE_agl"))
            .args(["build", "--release"])
            .current_dir(&d)
            .env("AGL_CLANG", &cc)
            .env("REAL_CLANG", &real)
            .env("SEEN", &seen)
            .output()
            .expect("run agl");
        (code(&o), read(&seen))
    };
    let (jump, align) = ("-jump-threading-threshold=0", "-align-all-functions=6");
    let first = format!(" -O2 {jump} {align}\n");
    assert_eq!(build("-jump*", ""), (0, format!("{first} -O2 {align}\n")));
    assert_eq!(build("-align*", ""), (0, format!("{first} -O2 {jump}\n")));
    assert_eq!(build("-jump*|-align*", ""), (0, format!("{first} -O2\n")));
    let (status, runs) = build("none", "echo 'no space left on device' >&2; exit 1");
    assert_ne!(status, 0);
    assert_eq!(runs, first);
}

/// BK-119: every call to the C library's math is one clang must leave alone.
/// The case's output shows it for `pow` only, as today's clang replaces no
/// other with one that answers differently.
#[cfg(unix)]
#[test]
fn build_keeps_each_math_call() {
    let cases = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/agl-run");
    let out = dir("build-math-calls");
    build_seen(&cases.join("0277-build-pow-constant-operand"), &out, &[]);
    let module = read(&out.join("prog.ll"));
    for f in ["pow", "sin", "exp"] {
        let calls: Vec<&str> = module
            .lines()
            .filter(|l| l.contains(&format!("call double @{f}(")))
            .collect();
        assert!(!calls.is_empty(), "no call to {f}");
        assert!(
            calls.iter().all(|l| l.ends_with(" nobuiltin")),
            "{calls:#?}"
        );
    }
}

/// `main` itself, then a task on the stack that an earlier one left: its
/// guard is still there. With one worker it is that stack, and not one that
/// another worker had ready.
#[test]
fn a_built_program_says_when_its_native_stack_runs_out() {
    native_overflow(
        "build-native-overflow",
        "  io.console.print(f\"{deep(49000)}\")?\n",
        "",
    );
    native_overflow(
        "build-native-overflow-task",
        "  for n in [1, 49000] {\n    let r = io.group(fn(g) -> Int {\n      let t = g.spawn(fn(t) { deep(n) })\n      return t.join()\n    })\n    io.console.print(f\"{r}\")?\n  }\n",
        "1\n",
    );
}

/// Builds a program with 1 MiB of stack whose `main` is `body`, which must
/// print `out`, then run out of native stack.
fn native_overflow(name: &str, body: &str, out: &str) {
    let main = format!(
        "module app\n\nfn deep(n: Int) -> Int {{\n  if n == 0 {{\n    return 0\n  }}\n  return deep(n - 1) + 1\n}}\n\npub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {{\n{body}  return Ok(())\n}}\n"
    );
    let d = package(name, &[("src/main.agl", &main)]);
    std::fs::write(
        d.join("agl.toml"),
        "[package]\nname = \"app\"\n\n[bootstrap.limits]\nstack_mib = 1\n",
    )
    .unwrap();
    let exe = d.join("prog");
    let o = agl_build(&["-o", exe.to_str().expect("utf-8 path")], &d);
    assert_eq!(code(&o), 0, "{o:?}");
    let ran = Command::new(&exe)
        .env("AGL_WORKERS", "1")
        .output()
        .expect("run the build");
    assert_eq!(code(&ran), 101, "{ran:?}");
    assert_eq!(String::from_utf8_lossy(&ran.stdout), out);
    assert_eq!(
        String::from_utf8_lossy(&ran.stderr),
        "agl: stack overflow: the program ran out of native stack\n"
    );
}

/// 1.5 GB holds the 1 GiB stack of `main`, not the 2 GiB that a stack is cut
/// from where there is room.
#[test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "macOS has no limit on address space"
)]
fn a_built_program_starts_under_a_limit_on_address_space() {
    let d = package(
        "build-address-space",
        &[(
            "src/main.agl",
            "module app\n\npub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {\n  io.console.print(\"ran\")?\n  return Ok(())\n}\n",
        )],
    );
    let exe = d.join("prog");
    let o = agl_build(&["-o", exe.to_str().expect("utf-8 path")], &d);
    assert_eq!(code(&o), 0, "{o:?}");
    let ran = Command::new("sh")
        .args(["-c", "ulimit -v 1500000 && exec \"$0\""])
        .arg(&exe)
        .output()
        .expect("run the build");
    assert_eq!(code(&ran), 0, "{ran:?}");
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "ran\n");
}

/// A spawned task recursing `depth` calls deep, its result printed.
fn deep_task(depth: &str) -> String {
    format!(
        "module app\n\nfn down(n: Int) -> Int {{\n  if n == 0 {{\n    return 0\n  }}\n  return down(n - 1) + 1\n}}\n\npub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {{\n  let n = io.group(fn(g) -> Int {{\n    let t = g.spawn(fn(t) {{ down({depth} + args.len()) }})\n    return t.join()\n  }})\n  io.console.print(f\"{{n}}\")?\n  return Ok(())\n}}\n"
    )
}

/// A compiled task runs as deep as the `calls` limit (BK-34), where
/// `agl run`'s task thread may run out first: 46000 calls deep it
/// prints, and past the limit it traps `StackOverflow` and frees all.
#[test]
fn build_deep_task_reaches_the_calls_limit() {
    let d = package("build-deep-task", &[("src/main.agl", &deep_task("46000"))]);
    let exe = d.join("prog");
    let o = agl_build(&["-o", exe.to_str().expect("utf-8 path")], &d);
    assert_eq!(code(&o), 0, "{o:?}");
    let ran = Command::new(&exe).output().expect("run the build");
    assert_eq!(code(&ran), 0, "{ran:?}");
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "46000\n");

    let d = package(
        "build-deep-task-limit",
        &[("src/main.agl", &deep_task("2000"))],
    );
    std::fs::write(
        d.join("agl.toml"),
        "[package]\nname = \"app\"\n\n[bootstrap.limits]\ncalls = 1000\n",
    )
    .unwrap();
    let exe = d.join("prog");
    let o = agl_build(&["-o", exe.to_str().expect("utf-8 path")], &d);
    assert_eq!(code(&o), 0, "{o:?}");
    let stats = d.join("stats");
    let ran = Command::new(&exe)
        .env("AGL_RT_STATS", &stats)
        .output()
        .expect("run the build");
    assert_eq!(code(&ran), 101, "{ran:?}");
    let err = String::from_utf8_lossy(&ran.stderr);
    assert!(
        err.contains("trap StackOverflow: more than 1000 calls deep"),
        "{err}"
    );
    assert!(
        read(&stats).lines().any(|l| l == "live 0"),
        "{}",
        read(&stats)
    );
}

/// Design 743: a reader over a package source, run to its end or
/// failing mid-line, leaves nothing live at exit (`AGL_RT_STATS`).
#[test]
fn a_built_stream_reader_leaves_nothing_live() {
    let cases = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/agl-run");
    for case in [
        "0111-build-stream-package-fill",
        "0116-build-stream-fails-mid-line",
    ] {
        let out = dir(&format!("build-stream-live-{case}"));
        let exe = out.join("prog");
        let o = agl_build(
            &["-o", exe.to_str().expect("utf-8 path")],
            &cases.join(case),
        );
        assert_eq!(code(&o), 0, "{case}: {o:?}");
        let stats = out.join("stats");
        let ran = Command::new(&exe)
            .env("AGL_RT_STATS", &stats)
            .output()
            .expect("run the build");
        assert_eq!(code(&ran), 0, "{case}: {ran:?}");
        assert!(
            read(&stats).lines().any(|l| l == "live 0"),
            "{case}: {}",
            read(&stats)
        );
    }
}

#[test]
fn build_writes_the_executable_where_o_says() {
    let d = package("build-output", &[("src/main.agl", BUILD_MAIN)]);
    let exe = d.join("out").join("prog");
    let o = agl_build(&["-o", exe.to_str().expect("utf-8 path")], &d);
    assert_eq!(code(&o), 0, "{o:?}");
    assert!(!d.join("target").exists(), "-o replaces the default path");
    let ran = Command::new(&exe).output().expect("run the build");
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "built\n");
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

/// #800's example: a type error in a file checked alone.
const LONE_TYPE_ERROR: &str = "module app\n\npub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {\n  let x: Int = \"s\"\n  return Ok(())\n}\n";
const LONE_CLEAN: &str = "module app\n\npub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {\n  let x: Int = 1\n  io.log.info(f\"{x}\")\n  return Ok(())\n}\n";

/// A file checked alone is checked as a one-module package: the type error
/// #800 found is reported, with the same lines package mode prints but for
/// the path (design 800, CKF-2, CKF-4).
#[test]
fn check_types_a_lone_file() {
    let d = dir("lone_type_error");
    std::fs::write(d.join("m.agl"), LONE_TYPE_ERROR).unwrap();
    let o = agl_in(&["check", "m.agl"], &d);
    assert_eq!(code(&o), 1, "{o:?}");
    let lone = stdout(&o);
    assert!(
        lone.contains("m.agl:4:16-4:19: error[type-value-mismatch]"),
        "{lone}"
    );

    let p = package("lone_type_error_pkg", &[("src/main.agl", LONE_TYPE_ERROR)]);
    let o = agl_in(&["check"], &p);
    assert_eq!(code(&o), 1, "{o:?}");
    assert_eq!(lone, stdout(&o).replace("src/main.agl", "m.agl"));

    let o = agl_in(&["--json", "check", "m.agl"], &d);
    assert_eq!(code(&o), 1, "{o:?}");
    let json = stdout(&o);
    assert!(
        json.contains("\"code\":\"type-value-mismatch\"") && json.contains("\"file\":\"m.agl\""),
        "{json}"
    );
}

#[test]
fn check_passes_a_clean_lone_file() {
    let d = dir("lone_clean");
    std::fs::write(d.join("m.agl"), LONE_CLEAN).unwrap();
    let o = agl_in(&["check", "m.agl"], &d);
    assert_eq!(code(&o), 0, "{o:?}");
    assert!(o.stdout.is_empty() && o.stderr.is_empty(), "{o:?}");
}

/// #800's second example: a refinement the checker cannot prove.
#[test]
fn check_proves_refinements_in_a_lone_file() {
    let d = dir("lone_refinement");
    std::fs::write(
        d.join("m.agl"),
        "module app\n\nimport std.http\n\npub fn page() -> http.Response {\n  http.text(700, \"x\")\n}\n",
    )
    .unwrap();
    let o = agl_in(&["check", "m.agl"], &d);
    assert_eq!(code(&o), 1, "{o:?}");
    let out = stdout(&o);
    assert!(
        out.contains("m.agl:6:13-6:16: error[contract-refinement-not-proved]"),
        "{out}"
    );
}

/// A lone file's `module` line places it, so it never mismatches its path.
#[test]
fn check_lone_file_in_a_nested_module() {
    let d = dir("lone_nested");
    std::fs::write(
        d.join("x.agl"),
        "module app.a.b\n\npub fn one() -> Int { 1 }\n",
    )
    .unwrap();
    let o = agl_in(&["check", "x.agl"], &d);
    assert_eq!(code(&o), 0, "{o:?}");
    assert!(o.stdout.is_empty(), "{o:?}");

    std::fs::write(
        d.join("t.spec.agl"),
        "module app.spec\n\nfn test_one(t: Test) {\n  t.equal(1, want: 1)\n}\n",
    )
    .unwrap();
    let o = agl_in(&["check", "t.spec.agl"], &d);
    assert_eq!(code(&o), 0, "{o:?}");
    assert!(o.stdout.is_empty(), "{o:?}");
}

/// A lone file whose module line names a reserved package: the synthetic
/// manifest's diagnostic moves to the module line, so nothing is silenced
/// (CKF-2).
#[test]
fn check_lone_file_named_std() {
    let d = dir("lone_std");
    std::fs::write(
        d.join("x.agl"),
        "module std\n\npub fn f() -> Int {\n  let x: Int = \"s\"\n  x\n}\n",
    )
    .unwrap();
    let o = agl_in(&["check", "x.agl"], &d);
    assert_eq!(code(&o), 1, "{o:?}");
    let out = stdout(&o);
    assert!(
        out.contains("x.agl:1:8-1:11: error[package-manifest-invalid]"),
        "{out}"
    );
}

/// A directory holding a whole package prints that package's whole report,
/// its manifest included (CKF-3).
#[test]
fn check_a_directory_holding_a_package() {
    let d = dir("holding_package");
    let app = d.join("app");
    std::fs::create_dir_all(app.join("src")).unwrap();
    std::fs::write(app.join("agl.toml"), "[package]\nname = \"std\"\n").unwrap();
    std::fs::write(app.join("src").join("main.agl"), LONE_CLEAN).unwrap();
    let o = agl_in(&["check", "."], &d);
    assert_eq!(code(&o), 1, "{o:?}");
    let out = stdout(&o);
    assert!(
        out.contains("app/agl.toml:2:8-2:13: error[package-manifest-invalid]"),
        "{out}"
    );
}

/// A `.agl` file in a package but outside `src/` and `spec/` is not one of
/// its source files: it is checked alone (CKF-5).
#[test]
fn check_a_non_source_file_in_a_package() {
    let p = package(
        "in_package_non_source",
        &[
            ("src/main.agl", LONE_CLEAN),
            ("examples/e.agl", LONE_TYPE_ERROR),
        ],
    );
    let o = agl_in(&["check", "examples/e.agl"], &p);
    assert_eq!(code(&o), 1, "{o:?}");
    let out = stdout(&o);
    assert!(
        out.contains("examples/e.agl:4:16-4:19: error[type-value-mismatch]"),
        "{out}"
    );
}

/// A package whose `src/main.agl` calls a sibling module whose signature
/// gives the wrong type, and whose sibling has a diagnostic of its own.
const SIBLING_MAIN: &str = "module app\n\nimport app.b\n\npub fn f() -> Int {\n  b.two()\n}\n";
const SIBLING_BAD: &str =
    "module app.b\n\npub fn two() -> String {\n  let y = 1\n  return \"2\"\n}\n";
const SIBLING_GOOD: &str = "module app.b\n\npub fn two() -> Int { 2 }\n";
const SIBLING_UNUSED: &str = "module app.b\n\npub fn two() -> Int {\n  let y = 1\n  return 2\n}\n";

/// A file inside a package: the package is checked, only that file's
/// diagnostics print, including one a sibling's signature causes (CKF-1).
#[test]
fn check_a_file_in_a_package_shows_only_that_file() {
    let p = package(
        "in_package_mismatch",
        &[("src/main.agl", SIBLING_MAIN), ("src/b/b.agl", SIBLING_BAD)],
    );
    let o = agl_in(&["check", "src/main.agl"], &p);
    assert_eq!(code(&o), 1, "{o:?}");
    let out = stdout(&o);
    assert!(
        out.contains("src/main.agl:6:3-6:10: error[type-value-mismatch]"),
        "{out}"
    );
    assert!(!out.contains("b.agl"), "{out}");
    assert!(stderr(&o).contains("1 diagnostic in other files"), "{o:?}");
}

#[test]
fn check_a_clean_file_in_a_package() {
    let p = package(
        "in_package_clean",
        &[
            ("src/main.agl", SIBLING_MAIN),
            ("src/b/b.agl", SIBLING_GOOD),
        ],
    );
    let o = agl_in(&["check", "src/main.agl"], &p);
    assert_eq!(code(&o), 0, "{o:?}");
    assert!(o.stdout.is_empty() && o.stderr.is_empty(), "{o:?}");
}

/// A sibling's diagnostic is hidden but still fails the check: the file's
/// own check may have been cut short by it (CKF-1).
#[test]
fn check_a_clean_file_with_a_broken_sibling() {
    let p = package(
        "in_package_broken_sibling",
        &[
            ("src/main.agl", SIBLING_MAIN),
            ("src/b/b.agl", SIBLING_UNUSED),
        ],
    );
    let o = agl_in(&["check", "src/main.agl"], &p);
    assert_eq!(code(&o), 1, "{o:?}");
    assert!(o.stdout.is_empty(), "{o:?}");
    assert!(stderr(&o).contains("1 diagnostic in other files"), "{o:?}");

    let o = agl_in(&["--json", "check", "src/main.agl"], &p);
    assert_eq!(code(&o), 1, "{o:?}");
    assert!(o.stdout.is_empty(), "{o:?}");
    assert!(stderr(&o).contains("1 diagnostic in other files"), "{o:?}");
}

/// The named file's type error is never computed: a sibling's syntax error
/// stops the package before types. The check still fails (CKF-1).
#[test]
fn check_a_file_whose_error_a_sibling_hides() {
    let p = package(
        "in_package_hidden_error",
        &[
            ("src/main.agl", LONE_TYPE_ERROR),
            (
                "src/b/b.agl",
                "module app.b\n\npub fn two() -> Int {\n  2 +\n",
            ),
        ],
    );
    let o = agl_in(&["check", "src/main.agl"], &p);
    assert_eq!(code(&o), 1, "{o:?}");
    assert!(o.stdout.is_empty(), "{o:?}");
    assert!(stderr(&o).contains("in other files"), "{o:?}");
}

/// A directory with no `agl.toml`: each file is checked alone (CKF-3).
#[test]
fn check_a_directory_of_lone_files() {
    let d = dir("lone_directory");
    std::fs::write(d.join("bad.agl"), LONE_TYPE_ERROR).unwrap();
    std::fs::write(d.join("good.agl"), LONE_CLEAN).unwrap();
    let o = agl_in(&["check", "."], &d);
    assert_eq!(code(&o), 1, "{o:?}");
    let out = stdout(&o);
    assert!(
        out.contains("bad.agl:4:16-4:19: error[type-value-mismatch]"),
        "{out}"
    );
    assert!(!out.contains("good.agl"), "{out}");
}

/// A directory inside a package: only its files print (CKF-1, CKF-3).
#[test]
fn check_a_directory_inside_a_package() {
    let p = package(
        "in_package_directory",
        &[("src/main.agl", SIBLING_MAIN), ("src/b/b.agl", SIBLING_BAD)],
    );
    let o = agl_in(&["check", "src/b"], &p);
    assert_eq!(code(&o), 1, "{o:?}");
    let out = stdout(&o);
    assert!(
        out.contains("src/b/b.agl:4:7-4:8: error[name-binding-unused]"),
        "{out}"
    );
    assert!(!out.contains("main.agl"), "{out}");
}

/// A syntax error, or no `module` line, prints what the per-file check
/// printed before design 800 (CKF-2).
#[test]
fn check_lone_file_syntax_unchanged() {
    let d = dir("lone_syntax");
    std::fs::write(d.join("broken.agl"), BROKEN).unwrap();
    let o = agl_in(&["check", "broken.agl"], &d);
    assert_eq!(code(&o), 1, "{o:?}");
    let out = stdout(&o);
    assert!(
        out.starts_with("broken.agl:3:21-3:22: error[syntax-delimiter-not-closed]"),
        "{out}"
    );
    assert_eq!(out.matches("error[").count(), 1, "{out}");

    std::fs::write(d.join("nomod.agl"), "fn f() -> Int { 1 }\n").unwrap();
    let o = agl_in(&["check", "nomod.agl"], &d);
    assert_eq!(code(&o), 1, "{o:?}");
    let out = stdout(&o);
    assert!(out.contains("error[syntax-module-line-missing]"), "{out}");
    assert_eq!(out.matches("error[").count(), 1, "{out}");

    std::fs::write(
        d.join("bytes.agl"),
        b"module app\n\nfn f() -> Int { 1 }\n\xff\n",
    )
    .unwrap();
    let o = agl_in(&["check", "bytes.agl"], &d);
    assert_eq!(code(&o), 1, "{o:?}");
    let out = stdout(&o);
    assert!(
        out.starts_with("bytes.agl:4:1-4:2: error[lex-encoding-invalid]"),
        "{out}"
    );
    assert_eq!(out.matches("error[").count(), 1, "{out}");

    std::fs::write(d.join("upper.agl"), "module App\n\nfn f() -> Int { 1 }\n").unwrap();
    let o = agl_in(&["check", "upper.agl"], &d);
    assert_eq!(code(&o), 1, "{o:?}");
    let out = stdout(&o);
    assert!(out.starts_with("upper.agl:1:8-"), "{out}");
    assert_eq!(out.matches("error[").count(), 1, "{out}");
}

/// A directory inside a package that names files of two modules: each
/// diagnostic prints once, and nothing is left to count (CKF-1, CKF-3).
#[test]
fn check_a_package_source_directory_prints_each_diagnostic_once() {
    let p = package(
        "source_directory_once",
        &[("src/main.agl", SIBLING_MAIN), ("src/b/b.agl", SIBLING_BAD)],
    );
    let o = agl_in(&["check", "src"], &p);
    assert_eq!(code(&o), 1, "{o:?}");
    let out = stdout(&o);
    let main = out
        .lines()
        .filter(|l| l.starts_with("src/main.agl:"))
        .count();
    let b = out
        .lines()
        .filter(|l| l.starts_with("src/b/b.agl:"))
        .count();
    assert_eq!((main, b), (1, 1), "{out}");
    assert_eq!(stderr(&o), "", "{o:?}");
}

/// A directory holding two packages and a lone file: each package is
/// checked once and the lone file alone, every diagnostic printed once
/// (CKF-1, CKF-2, CKF-3).
#[test]
fn check_a_directory_of_packages_and_a_lone_file() {
    let d = dir("packages_and_lone");
    let unused = "module app\n\nfn f() -> Int {\n  let x = 1\n  return 0\n}\n";
    for name in ["a", "b"] {
        std::fs::create_dir_all(d.join(name).join("src")).unwrap();
        std::fs::write(d.join(name).join("agl.toml"), "[package]\nname = \"app\"\n").unwrap();
        std::fs::write(d.join(name).join("src").join("main.agl"), unused).unwrap();
    }
    // An unused binding and a type error.
    std::fs::write(d.join("c.agl"), LONE_TYPE_ERROR).unwrap();
    let o = agl_in(&["check", "."], &d);
    assert_eq!(code(&o), 1, "{o:?}");
    let out = stdout(&o);
    let count = |file: &str| {
        out.lines()
            .filter(|l| l.starts_with(&format!("./{file}:")))
            .count()
    };
    assert_eq!(
        (
            count("a/src/main.agl"),
            count("b/src/main.agl"),
            count("c.agl")
        ),
        (1, 1, 2),
        "{out}"
    );
}

/// A file reached through a symlinked directory in `src/` is not one the
/// package reads, so it is checked alone; so is one reached through `..`
/// after a symlink (CKF-2, CKF-5).
#[cfg(unix)]
#[test]
fn check_a_file_through_a_symlinked_directory_alone() {
    let p = package(
        "symlinked_directory",
        &[
            ("src/main.agl", "module app\n\npub fn g() -> Int { 1 }\n"),
            ("elsewhere/b.agl", "module app\n\nfn f( -> Int {\n"),
            ("main.agl", LONE_TYPE_ERROR),
        ],
    );
    std::os::unix::fs::symlink("../elsewhere", p.join("src").join("link")).unwrap();
    let o = agl_in(&["check", "src/link/b.agl"], &p);
    assert_eq!(code(&o), 1, "{o:?}");
    let out = stdout(&o);
    assert!(out.starts_with("src/link/b.agl:3:"), "{out}");
    assert!(out.contains("error[syntax-"), "{out}");

    let o = agl_in(&["check", "src/link/../main.agl"], &p);
    assert_eq!(code(&o), 1, "{o:?}");
    let out = stdout(&o);
    assert!(
        out.contains("src/link/../main.agl:4:16-4:19: error[type-value-mismatch]"),
        "{out}"
    );
}

/// A file under a hidden directory in `src/` is not one the package reads,
/// so it is checked alone (CKF-5).
#[test]
fn check_a_file_under_a_hidden_directory_alone() {
    let p = package(
        "hidden_directory",
        &[
            ("src/main.agl", "module app\n\npub fn g() -> Int { 1 }\n"),
            ("src/.hid/h.agl", LONE_TYPE_ERROR),
        ],
    );
    let o = agl_in(&["check", "src/.hid/h.agl"], &p);
    assert_eq!(code(&o), 1, "{o:?}");
    let out = stdout(&o);
    assert!(
        out.contains("src/.hid/h.agl:4:16-4:19: error[type-value-mismatch]"),
        "{out}"
    );
}

/// A package past the size `agl` keeps results from: one function in
/// `src/main.agl`, its test, and the rest beside it.
fn large_package(name: &str) -> PathBuf {
    use std::fmt::Write as _;
    let mut many = String::from("module app\n");
    for i in 0..1300 {
        let _ = write!(
            many,
            "\nfn f{i}(n: Int) -> Int {{\n  let r = n + {i}\n  return r\n}}\n"
        );
    }
    assert!(many.len() > 64 * 1024);
    let test = "module app\n\nfn test_one(t: Test) {\n  t.equal(one(), want: 1)\n}\n";
    let files = [
        ("src/main.agl", MAIN),
        ("src/main_test.agl", test),
        ("src/many.agl", &many),
    ];
    package(name, &files)
}

const MAIN: &str = "module app\n\nfn one() -> Int {\n  let r = f1(0)\n  return r\n}\n";

/// `agl <args>` in the package `at` with the cache directory `cache`.
fn agl_keeping(args: &[&str], at: &Path, cache: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_agl"))
        .args(args)
        .current_dir(at)
        .env("AGL_CACHE_DIR", cache)
        .output()
        .expect("run agl")
}

#[test]
fn check_keeps_results_of_a_large_package_only() {
    let d = large_package("cache-large");
    let cache = dir("cache-large-kept").join("made/on/demand");
    let clean = agl_keeping(&["check"], &d, &cache);
    assert_eq!(code(&clean), 0, "{clean:?}");
    let kept = names(&cache);
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert!(kept[0].starts_with("check-"), "{kept:?}");
    let whole = std::fs::read(cache.join(&kept[0])).expect("read");

    // Reused, by the commands that lower too: nothing changed to write.
    for args in [&["check"][..], &["test"], &["check", "src/main.agl"]] {
        let o = agl_keeping(args, &d, &cache);
        assert_eq!(code(&o), 0, "{o:?}");
        assert_eq!(names(&cache), kept);
        assert!(std::fs::read(cache.join(&kept[0])).expect("read") == whole);
    }

    std::fs::write(d.join("src/main.agl"), MAIN.replace("f1(0)", "f1(\"0\")")).expect("write");
    let warm = agl_keeping(&["check"], &d, &cache);
    assert_eq!(code(&warm), 1);
    let scratch = agl_keeping(&["check"], &d, Path::new(""));
    assert_eq!(warm.stdout, scratch.stdout);

    // A file that is no cache of this build is written anew.
    std::fs::write(cache.join(&kept[0]), "not a cache").expect("write");
    std::fs::write(d.join("src/main.agl"), MAIN).expect("write");
    assert_eq!(code(&agl_keeping(&["check"], &d, &cache)), 0);
    assert_eq!(names(&cache), kept);

    // A run of the tests keeps results as a check does.
    std::fs::remove_file(cache.join(&kept[0])).expect("remove");
    assert_eq!(code(&agl_keeping(&["test"], &d, &cache)), 0);
    assert_eq!(names(&cache), kept);

    let small = package("cache-small", &[("src/main.agl", CANONICAL_APP)]);
    let cache = dir("cache-small-kept").join("cache");
    assert_eq!(code(&agl_keeping(&["check"], &small, &cache)), 0);
    assert!(!cache.exists());
}

const CANONICAL_APP: &str = "module app\n\nfn f(a: Int) -> Int {\n  a + 1\n}\n";

#[test]
fn check_works_with_no_place_to_keep_results() {
    let d = large_package("cache-nowhere");
    let file = dir("cache-nowhere-kept").join("file");
    std::fs::write(&file, "").expect("write");
    for cache in [&file, &file.join("below"), Path::new("")] {
        let o = agl_keeping(&["check"], &d, cache);
        assert_eq!(code(&o), 0, "{o:?}");
        assert!(o.stdout.is_empty() && o.stderr.is_empty(), "{o:?}");
    }
    assert_eq!(read(&file), "");
    assert_eq!(names(&d), ["agl.toml", "src"]);
}

#[test]
fn a_write_removes_what_no_run_wrote_for_30_days() {
    let d = large_package("cache-old");
    let cache = dir("cache-old-kept");
    let day = std::time::Duration::from_secs(24 * 60 * 60);
    let old = ["check-0123456789abcdef", "check-0123456789abcdef.12.tmp"];
    // Too young, or not a name `agl` gives a file.
    let stay = [
        "check-0123456789abcde",
        "check-0123456789abcdef.12",
        "check-0123456789abcdef.12.tmp.bak",
        "check-0123456789abcdef.tmp",
        "check-0123456789abcdef.x.tmp",
        "check-0123456789abcdefg",
        "check-fedcba9876543210",
        "check-links.sh",
        "other",
    ];
    for name in old.iter().chain(&stay) {
        let days = if *name == "check-fedcba9876543210" {
            29
        } else {
            31
        };
        let f = std::fs::File::create(cache.join(name)).expect("create");
        f.set_modified(std::time::SystemTime::now() - days * day)
            .expect("set the time");
    }
    assert_eq!(code(&agl_keeping(&["check"], &d, &cache)), 0);
    let left = names(&cache);
    assert_eq!(left.len(), stay.len() + 1, "{left:?}");
    for name in stay {
        assert!(left.iter().any(|l| l == name), "{name}: {left:?}");
    }
}

/// The name `agl` gives the results it keeps of the package `d`, learnt
/// from a check that keeps them in `cache`, where the file is removed.
fn kept_at(d: &Path, cache: &Path) -> PathBuf {
    assert_eq!(code(&agl_keeping(&["check"], d, cache)), 0);
    let kept = names(cache);
    assert_eq!(kept.len(), 1, "{kept:?}");
    let at = cache.join(kept.first().expect("a name"));
    std::fs::remove_file(&at).expect("remove");
    at
}

#[test]
fn a_write_that_fails_leaves_no_temporary_file() {
    let d = large_package("cache-blocked");
    let cache = dir("cache-blocked-kept");
    let at = kept_at(&d, &cache);
    std::fs::create_dir(&at).expect("mkdir");
    let o = agl_keeping(&["check"], &d, &cache);
    assert_eq!(code(&o), 0, "{o:?}");
    assert!(o.stdout.is_empty() && o.stderr.is_empty(), "{o:?}");
    assert_eq!(names(&cache).len(), 1, "{:?}", names(&cache));
    assert!(at.is_dir());
}

/// Opening a pipe that nothing writes to waits for ever.
#[cfg(unix)]
#[test]
fn a_pipe_in_place_of_the_kept_results_is_not_read() {
    let d = large_package("cache-pipe");
    let cache = dir("cache-pipe-kept");
    let at = kept_at(&d, &cache);
    let made = Command::new("mkfifo").arg(&at).status().expect("mkfifo");
    assert!(made.success());
    let mut child = Command::new(env!("CARGO_BIN_EXE_agl"))
        .arg("check")
        .current_dir(&d)
        .env("AGL_CACHE_DIR", &cache)
        .spawn()
        .expect("run agl");
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let status = loop {
        if let Some(status) = child.try_wait().expect("wait") {
            break status;
        }
        if std::time::Instant::now() > end {
            child.kill().expect("kill");
            panic!("agl still waits on the pipe");
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    assert!(status.success());
    assert!(at.is_file(), "written in its place");
}

/// `agl build` with `flags` in the package `at`, kept in `cache`, through a
/// clang that adds a line to `calls` for each unit it compiles. Every program
/// is cut into units.
#[cfg(unix)]
fn build_counted(at: &Path, cache: &Path, flags: &[&str]) -> (usize, Output) {
    use std::os::unix::fs::PermissionsExt;
    let (cc, calls) = (at.join("cc"), at.join("calls"));
    if !cc.exists() {
        let text = "#!/bin/sh\ncase \" $* \" in *' -c '*) echo unit >>\"$CALLS\" ;; esac\nexec \"$REAL_CLANG\" \"$@\"\n";
        std::fs::write(&cc, text).unwrap();
        std::fs::set_permissions(&cc, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    std::fs::write(&calls, "").unwrap();
    let real = std::env::var("AGL_CLANG").unwrap_or_else(|_| "clang".into());
    let o = Command::new(env!("CARGO_BIN_EXE_agl"))
        .args(["build", "-o", "prog"])
        .args(flags)
        .current_dir(at)
        .env("AGL_CLANG", "./cc")
        .env("REAL_CLANG", real)
        .env("CALLS", &calls)
        .env("AGL_BUILD_SPLIT_FROM", "0")
        .env("AGL_CACHE_DIR", cache)
        .output()
        .expect("run agl");
    assert_eq!(code(&o), 0, "{o:?}");
    let ran = Command::new(at.join("prog")).output().expect("run prog");
    (read(&calls).lines().count(), ran)
}

/// A program of three modules that ends in a trap, whose trace names a
/// location in two of them.
#[cfg(unix)]
fn package_of_units(name: &str) -> PathBuf {
    let main = "module app\n\nimport app.a\nimport app.b\n\npub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {\n  io.console.print(f\"{a.sum([1, 2, 3])} {b.limit} {b.names()}\")?\n  io.console.print(f\"{b.over(args.len())}\")?\n  return Ok(())\n}\n";
    let a = "module app.a\n\npub fn sum(xs: List<Int>) -> Int {\n  var n = 0\n  for x in xs.seq().map(fn(x) { x * 2 }) {\n    n = n + x\n  }\n  return n\n}\n";
    let b = "module app.b\n\npub let limit: Int = 4\n\npub fn names() -> String {\n  return [\"a\", \"b\"].map(fn(s) { f\"{s}{limit}\" }).get(1).or(\"\")\n}\n\npub fn over(n: Int) -> Int {\n  let xs = [1, 2]\n  assert xs.len() == n, \"none\"\n  return n\n}\n";
    let files = [
        ("src/main.agl", main),
        ("src/a/a.agl", a),
        ("src/b/b.agl", b),
    ];
    package(name, &files)
}

/// BK-163: a wrapper named by a path is known by its own text, not by the
/// `clang` on the `PATH`.
#[cfg(unix)]
#[test]
fn build_compiles_again_when_the_named_clang_changed() {
    let d = package_of_units("build-units-wrapper");
    let cache = d.join("cache");
    let (all, first) = build_counted(&d, &cache, &[]);
    let cc = d.join("cc");
    std::fs::write(&cc, read(&cc) + "# changed\n").unwrap();
    assert_eq!(build_counted(&d, &cache, &[]), (all, first));
}

/// BK-162, BK-163: a build compiles the units whose text it has not seen, and
/// the program is the one a build from nothing gives.
#[cfg(unix)]
#[test]
fn build_compiles_only_the_units_an_edit_changes() {
    let d = package_of_units("build-units");
    let cache = d.join("cache");
    let (all, first) = build_counted(&d, &cache, &[]);
    assert!(all >= 4, "{all} units");
    let out = String::from_utf8_lossy(&first.stdout).into_owned();
    assert_eq!(out, "12 4 b4\n", "{first:?}");
    assert_eq!(first.status.code(), Some(101), "{first:?}");
    let trace = String::from_utf8_lossy(&first.stderr).into_owned();
    assert!(trace.contains("src/b/b.agl:11:3"), "{trace}");
    assert!(trace.contains("src/main.agl:8:"), "{trace}");

    let (again, same) = build_counted(&d, &cache, &[]);
    assert_eq!((again, &same), (0, &first), "nothing changed");
    // The other level is another object.
    let (release, same) = build_counted(&d, &cache, &["--release"]);
    assert_eq!(release, all, "a first release");
    assert_eq!(same.stdout, first.stdout);

    // A line more in one function: its unit, that of `main`, which inlines it,
    // and the one with the locations.
    let b = read(&d.join("src/b/b.agl"));
    let edited = b.replace("  let xs", "  let _ = n + 1\n  let xs");
    assert_ne!(edited, b);
    std::fs::write(d.join("src/b/b.agl"), edited).unwrap();
    let (some, ran) = build_counted(&d, &cache, &[]);
    assert_eq!((some, all), (3, 6));
    let scratch = build_counted(&d, Path::new(""), &[]);
    assert_eq!(scratch, (all, ran));
    let trace = String::from_utf8_lossy(&scratch.1.stderr).into_owned();
    assert!(trace.contains("src/b/b.agl:12:3"), "{trace}");
}

/// BK-163: an object that is damaged is made again, one no build used for a
/// week goes, and a cache directory that cannot be made changes nothing.
#[cfg(unix)]
#[test]
fn build_does_without_what_was_kept() {
    let d = package_of_units("build-units-damaged");
    let cache = d.join("cache");
    let (all, first) = build_counted(&d, &cache, &[]);
    let objects = cache.join("objects");
    let kept = names(&objects);
    assert_eq!(kept.len(), all);
    for name in &kept {
        std::fs::write(objects.join(name), "no object").unwrap();
    }
    assert_eq!(build_counted(&d, &cache, &[]), (all, first.clone()));
    assert_eq!(build_counted(&d, &cache, &[]), (0, first.clone()));
    std::fs::write(d.join("file"), "").unwrap();
    assert_eq!(build_counted(&d, &d.join("file"), &[]), (all, first));
    assert_eq!(read(&d.join("file")), "");
}
