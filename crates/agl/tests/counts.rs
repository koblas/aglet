//! The check of counts at each task's end (DOC-SPEC 15, "Memory safety is
//! a property of the runtime", requirement 4; design 940, PR 4), shown to
//! find what it is for: a compiled program whose counts are wrong.
//!
//! No AGL source gives one, so each test breaks the compiled module of
//! `fixtures/counts`: clang is a wrapper (`AGL_CLANG`) that leaves out one
//! call of the `.ll`, or writes it twice, and refuses a module without
//! exactly that one. `AGL_RT_STATS` stays unset: the check must not need
//! it. A second release is found only while the freed object is held back,
//! so the ones here come right after the first.
//!
//! A plain build has the check and a release does not (MS-10), so a release
//! runs each program with a release missed as if nothing were wrong. One with
//! a release written twice is not run there: it reads freed memory. This
//! `agl` is a debug build, whose runtimes also check themselves; that of an
//! installed `agl` does not, so [`Kind::Installed`] compiles one.

// reason: a test harness; a failed setup step should stop the test.
#![allow(clippy::panic, clippy::expect_used, clippy::unwrap_used)]

// reason: the other suites share more of it.
#[allow(dead_code)]
mod common;

use common::output_within;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::OnceLock;

#[path = "../../agl-llvm/runtime.rs"]
mod runtime;

/// The release of a list.
const RELEASE: &str = "agl_rt_release(ptr";
/// The release of the narrowed capabilities a frame made.
const FREE_VIEWS: &str = "agl_rt_views_free(";

/// How a program is built.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Plain,
    /// `--release`.
    Release,
    /// Plain, with the runtime that an `agl` built with `cargo build
    /// --release` carries.
    Installed,
}

/// The runtime of a plain build by an installed `agl`, compiled once. One test
/// alone may use it: nextest runs each in its own process.
fn installed() -> &'static Path {
    static ARCHIVE: OnceLock<PathBuf> = OnceLock::new();
    ARCHIVE.get_or_init(|| {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("counts");
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("installed.a");
        let rt = Path::new(env!("CARGO_MANIFEST_DIR")).join("../agl-rt");
        let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".into());
        let ran = runtime::compile(&rustc, None, &rt, &out, &[runtime::COUNTS])
            .output()
            .unwrap();
        assert!(ran.status.success(), "{ran:?}");
        out
    })
}

/// What to do to the one call that starts with `call` in the blocks of
/// function `func` whose labels start with `block`.
struct Fault {
    call: &'static str,
    func: &'static str,
    block: &'static str,
    /// Written twice, rather than left out.
    twice: bool,
}

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/counts")
}

/// The name in the module of the fixture's function `name`: a file's
/// functions are numbered in order.
fn emitted(name: &str) -> String {
    let text = std::fs::read_to_string(fixture().join("src/main.agl")).unwrap();
    let at = text
        .lines()
        .filter_map(|l| l.strip_prefix("pub ").unwrap_or(l).strip_prefix("fn "))
        .position(|l| l.starts_with(&format!("{name}(")))
        .unwrap_or_else(|| panic!("the fixture has no function `{name}`"));
    format!("@f{at}(")
}

/// Builds the fixture as `name` with `fault` in its module, if any: what
/// the build printed, and the program.
fn build(name: &str, kind: Kind, fault: Option<&Fault>) -> (Output, PathBuf) {
    let name = format!("{name}-{kind:?}");
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("counts");
    std::fs::create_dir_all(&dir).unwrap();
    let (exe, cc) = (dir.join(&name), dir.join(format!("{name}-cc")));
    let _ = std::fs::remove_file(&exe);
    let edit = fault.map_or("cat".into(), |f| {
        format!(
            "awk -v call='{}' -v name='{}' -v block='{}' -v twice={} '{EDIT}'",
            f.call,
            emitted(f.func),
            f.block,
            i32::from(f.twice)
        )
    });
    let clang = std::env::var("AGL_CLANG").unwrap_or_else(|_| "clang".into());
    let (swap, swapped) = match kind {
        Kind::Plain | Kind::Release => (String::new(), ""),
        Kind::Installed => (
            format!(
                "  */libagl_rt.a) a='{}' swapped=1 ;;\n",
                installed().display()
            ),
            "[ -n \"$swapped\" ] || { echo 'counts.rs: no runtime to replace' >&2; exit 1; }\n",
        ),
    };
    std::fs::write(
        &cc,
        format!(
            "#!/bin/sh\nswapped=\nfor a; do\n  shift\n  case $a in\n{swap}  *.ll)\n    {edit} <\"$a\" >\"$a.edited.ll\" || {{ echo 'counts.rs: not one such call' >&2; exit 1; }}\n    a=$a.edited.ll\n    ;;\n  esac\n  set -- \"$@\" \"$a\"\ndone\n{swapped}exec '{clang}' \"$@\"\n"
        ),
    )
    .unwrap();
    std::fs::set_permissions(&cc, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut agl = Command::new(env!("CARGO_BIN_EXE_agl"));
    agl.arg("build")
        .arg("-o")
        .arg(&exe)
        .env("AGL_CLANG", &cc)
        .current_dir(fixture());
    if kind == Kind::Release {
        agl.arg("--release");
    }
    let out = output_within(agl, None).expect("`agl build` ends in time");
    (out, exe)
}

/// Prints the module with the fault. Its status says whether there was
/// exactly one call to edit.
const EDIT: &str = r#"
/^define / { inside = index($0, " " name) > 0 }
/^[a-z0-9_.]+:/ { here = index($0, block) == 1 }
inside && here && index($0, "  call void @" call) == 1 { found++; if (twice) { print; print }; next }
{ print }
END { exit found != 1 }"#;

/// The program built as `name` with `fault`, which must build.
fn built(name: &str, kind: Kind, fault: Option<&Fault>) -> PathBuf {
    let (out, exe) = build(name, kind, fault);
    assert!(out.status.success(), "{name} does not build: {out:?}");
    exe
}

/// Runs `exe` with argument `way`, without the stats: status, standard
/// output and standard error.
fn run(exe: &Path, way: &str) -> (i32, String, String) {
    let mut program = Command::new(exe);
    program.arg(way).env_remove("AGL_RT_STATS");
    let out = output_within(program, None).expect("the program ends in time");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// The one line the check writes when `who` ends with the fixture's list
/// and its two strings.
fn left(who: &str) -> String {
    left_of(3, who)
}

/// The same for `n` values.
fn left_of(n: usize, who: &str) -> String {
    format!("agl: count error: {who} ended with {n} values not released\n")
}

const TRAPPED: &str = "src/main.agl:16:3: trap Assertion: dies\n  src/main.agl:16:3\n  src/main.agl:51:23\n  src/main.agl:51:7\n";

/// What the program prints for each argument, unless its counts are wrong.
const WAYS: [(&str, i32); 7] = [
    ("main", 2),
    ("spawned", 2),
    ("isolated", 0),
    ("cancelled", 0),
    ("crossed", 2),
    ("viewed", 0),
    ("views", 0),
];

/// `exe` runs clean each way.
fn is_clean(exe: &Path) {
    for (way, got) in WAYS {
        assert_eq!(
            run(exe, way),
            (0, format!("{way} {got}\n"), String::new()),
            "{way}"
        );
    }
    assert_eq!(run(exe, "trapped"), (101, String::new(), TRAPPED.into()));
}

#[test]
fn the_unedited_program_runs_clean() {
    for kind in [Kind::Plain, Kind::Release] {
        is_clean(&built("clean", kind, None));
    }
}

/// The program with the release that `fault` leaves out, built plain. A
/// release does not find it, whichever way it runs.
fn missed(name: &str, fault: &Fault) -> PathBuf {
    is_clean(&built(name, Kind::Release, Some(fault)));
    built(name, Kind::Plain, Some(fault))
}

/// The same fault is the spawned task's or `main`'s, whichever ran it. A
/// spawned task's is found as it ends, so `main` prints nothing more.
#[test]
fn a_release_missed_names_the_task_that_ended() {
    let exe = missed(
        "missed",
        &Fault {
            call: RELEASE,
            func: "holds",
            block: "let",
            twice: false,
        },
    );
    assert_eq!(
        run(&exe, "spawned"),
        (
            3,
            String::new(),
            left("task 1 (spawned at src/main.agl:47:7)")
        )
    );
    assert_eq!(run(&exe, "main"), (3, "main 2\n".into(), left("`main`")));
}

/// The cleanup pad of a trap: a trapped task's report comes first, and a
/// body of `io.isolate` counts for the task that called it (MS-11).
#[test]
fn a_release_missed_by_a_cleanup_pad_is_found() {
    let exe = missed(
        "pad",
        &Fault {
            call: RELEASE,
            func: "dies",
            block: "unwind",
            twice: false,
        },
    );
    let (status, out, err) = run(&exe, "trapped");
    assert_eq!((status, out.as_str()), (3, ""));
    let line = left("task 1 (spawned at src/main.agl:51:7)");
    let report = err
        .strip_suffix(&line)
        .unwrap_or_else(|| panic!("no `{line}` at the end of:\n{err}"));
    assert!(
        report.starts_with("src/main.agl:16:3: trap Assertion: dies\n"),
        "{err}"
    );
    assert_eq!(
        run(&exe, "isolated"),
        (
            3,
            String::new(),
            left("task 1 (spawned at src/main.agl:55:15)")
        )
    );
}

/// A body that returned must have freed the narrowed capabilities it made:
/// only those a trap left are freed for it.
#[test]
fn views_left_by_a_body_that_returned_are_found() {
    let exe = missed(
        "views",
        &Fault {
            call: FREE_VIEWS,
            func: "narrows",
            block: "endmatch",
            twice: false,
        },
    );
    assert_eq!(
        run(&exe, "views"),
        (
            3,
            String::new(),
            left_of(2, "task 1 (spawned at src/main.agl:72:7)")
        )
    );
    assert_eq!(
        run(&exe, "viewed"),
        (3, "viewed 0\n".into(), left_of(2, "`main`"))
    );
}

#[test]
fn a_release_missed_by_a_cancelled_task_is_found() {
    let exe = missed(
        "cancelled",
        &Fault {
            call: RELEASE,
            func: "waits",
            block: "tryerr",
            twice: false,
        },
    );
    assert_eq!(
        run(&exe, "cancelled"),
        (
            3,
            String::new(),
            left("task 1 (spawned at src/main.agl:64:15)")
        )
    );
}

/// A result crossed from the task that made it, so no task is named.
#[test]
fn a_crossed_value_never_released_is_the_programs() {
    let exe = missed(
        "crossed",
        &Fault {
            call: RELEASE,
            func: "takes",
            block: "let",
            twice: false,
        },
    );
    assert_eq!(
        run(&exe, "crossed"),
        (3, "crossed 2\n".into(), left("the program"))
    );
}

#[test]
fn a_release_written_twice_is_a_count_error_at_once() {
    let exe = built(
        "twice",
        Kind::Plain,
        Some(&Fault {
            call: RELEASE,
            func: "holds",
            block: "let",
            twice: true,
        }),
    );
    for way in ["spawned", "main"] {
        assert_eq!(
            run(&exe, way),
            (3, String::new(), "agl: count error\n".into()),
            "{way}"
        );
    }
}

/// As above for a value that crossed tasks, whose marked count is taken
/// from atomically.
#[test]
fn a_crossed_value_released_twice_is_a_count_error_at_once() {
    let exe = built(
        "crossed-twice",
        Kind::Plain,
        Some(&Fault {
            call: RELEASE,
            func: "takes",
            block: "let",
            twice: true,
        }),
    );
    assert_eq!(
        run(&exe, "crossed"),
        (3, String::new(), "agl: count error\n".into())
    );
}

/// An edit that finds nothing to break must not pass for a fault.
#[test]
fn a_fault_with_no_release_to_edit_does_not_build() {
    let fault = Fault {
        call: RELEASE,
        func: "makes",
        block: "let",
        twice: false,
    };
    let (out, exe) = build("nothing", Kind::Plain, Some(&fault));
    assert!(!out.status.success(), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("counts.rs: not one such call"),
        "{out:?}"
    );
    assert!(!exe.exists());
}

/// A plain build by an installed `agl` finds a release missed and one written
/// twice, though its runtime does not check itself.
#[test]
fn an_installed_agl_builds_programs_that_check_their_counts() {
    is_clean(&built("clean", Kind::Installed, None));
    let mut fault = Fault {
        call: RELEASE,
        func: "holds",
        block: "let",
        twice: false,
    };
    let exe = built("missed", Kind::Installed, Some(&fault));
    assert_eq!(run(&exe, "main"), (3, "main 2\n".into(), left("`main`")));
    fault.twice = true;
    let exe = built("twice", Kind::Installed, Some(&fault));
    assert_eq!(
        run(&exe, "main"),
        (3, String::new(), "agl: count error\n".into())
    );
}
