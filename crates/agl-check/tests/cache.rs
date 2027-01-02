//! A check that reuses an earlier run's results reports and lowers what a
//! check from scratch does (design 927). The counts say how much it did.

#![allow(clippy::panic, clippy::expect_used)]

use agl_check::build::{
    Build, Loaded, Source, check_build, check_build_cached, load_build, lower_build,
    lower_build_cached,
};
use agl_check::cache::Cache;
use agl_check::{Checks, PackageSource, Report};
use std::path::{Path, PathBuf};

const MANIFEST: &str = "[package]\nname = \"app\"\n";

const LIMITS: &str = "module app.limits

let top: Int = 100

@deprecated(\"use `twice`\")
pub fn doubled(n: Int) -> Int {
  n * 2
}

pub fn twice(n: Int) -> Int {
  let r = n + n
  return r
}

pub type Pct = Int in 0..=top
";

const SHAPES: &str = "module app.shapes

fn helper(n: Int) -> Int {
  let r = n + 1
  return r
}

pub type Shape =
  | Square(side: Int)
  | Rect(w: Int, h: Int)

pub fn first<T>(a: T; b: T) -> T {
  let _ = b
  return a
}

pub fn area(s: Shape) -> Int {
  match s {
    Square(side) => helper(side) * side,
    Rect(w, h) => w * h,
  }
}
";

const MAIN: &str = "module app

import app.limits
import app.shapes

pub fn run(n: Int) -> Int {
  let s = shapes.Square(limits.twice(n))
  return shapes.area(shapes.first(s, b: s))
}

pub fn capped(n: Int) -> Int {
  match limits.Pct.of(n) {
    Some(p) => p,
    None => 0,
  }
}
";

const MAIN_TEST: &str = "module app

fn test_run(t: Test) {
  t.equal(run(1), want: 6)
}
";

type Files = Vec<(String, String)>;

fn start() -> Files {
    [
        ("src/limits/limits.agl", LIMITS),
        ("src/main.agl", MAIN),
        ("src/main_test.agl", MAIN_TEST),
        ("src/shapes/shapes.agl", SHAPES),
    ]
    .map(|(p, t)| (p.to_string(), t.to_string()))
    .to_vec()
}

fn edit(files: &mut Files, path: &str, from: &str, to: &str) {
    let (_, text) = files
        .iter_mut()
        .find(|(p, _)| p == path)
        .unwrap_or_else(|| panic!("no {path}"));
    assert!(text.contains(from), "{path} has no {from:?}");
    *text = text.replacen(from, to, 1);
}

fn build(files: &Files) -> Build {
    let src = PackageSource {
        manifest: MANIFEST.into(),
        files: files
            .iter()
            .map(|(p, t)| (p.clone(), t.clone().into_bytes()))
            .collect(),
    };
    load_build(src, "/app", &mut |_, _| None)
}

/// Lowering recurses over the syntax: every test runs on its stack.
fn deep(f: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(agl_interp::STACK_SIZE)
        .spawn(f)
        .expect("a thread")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

fn said(r: &Report) -> String {
    format!("{r:?}")
}

/// What was saved, read back as the next process would.
fn reopened(cache: &Cache, saved: &mut Vec<u8>) -> Cache {
    if let Some(bytes) = cache.write() {
        *saved = bytes;
    }
    Cache::read(saved)
}

/// Checks and lowers `make`'s build with the cache in `saved` and without
/// one, and compares; returns how many files the warm check typed and
/// judged the format of. The lowering that follows types only the files
/// the check found something in.
fn same(what: &str, make: &dyn Fn() -> Build, saved: &mut Vec<u8>) -> (usize, usize) {
    let mut cache = Cache::read(saved);
    let warm = check_build_cached(make(), &mut cache);
    assert_eq!(said(&warm), said(&check_build(make())), "check: {what}");
    let counts = (cache.typed(), cache.formatted());
    let mut cache = reopened(&cache, saved);
    for checks in [Checks::All, Checks::Release] {
        let (report, program) = lower_build_cached(make(), checks, &mut cache);
        let (want_report, want) = lower_build(make(), checks);
        assert_eq!(
            said(&report),
            said(&want_report),
            "lower {checks:?}: {what}"
        );
        assert!(
            format!("{program:?}") == format!("{want:?}"),
            "program {checks:?}: {what}"
        );
    }
    reopened(&cache, saved);
    counts
}

#[test]
fn each_edit_of_a_series_checks_as_from_scratch() {
    deep(|| {
        const LIM: &str = "src/limits/limits.agl";
        const SHA: &str = "src/shapes/shapes.agl";
        const MAI: &str = "src/main.agl";
        // What it is, the file, the edit, and how many files are typed:
        // `None` where the file set or an error decides it.
        let steps: &[(&str, &str, &str, &str, Option<usize>)] = &[
            (
                "grow a body above other declarations",
                SHA,
                "  let r = n + 1\n",
                "  let one = 1\n  let two = one + one\n  let r = n + two - one\n",
                Some(1),
            ),
            (
                "shrink it",
                SHA,
                "  let two = one + one\n  let r = n + two - one\n",
                "  let r = n + one\n",
                Some(1),
            ),
            (
                "rename a local",
                LIM,
                "let r = n + n\n  return r",
                "let sum = n + n\n  return sum",
                Some(1),
            ),
            (
                "comment in a body",
                LIM,
                "  let sum",
                "  // the sum\n  let sum",
                Some(1),
            ),
            (
                "a type error in another module",
                SHA,
                "=> w * h",
                "=> \"no\"",
                Some(1),
            ),
            (
                "another error there",
                SHA,
                "=> \"no\"",
                "=> missing",
                Some(1),
            ),
            (
                "an edit elsewhere with the error standing",
                LIM,
                "n + n",
                "n * 2",
                Some(2),
            ),
            ("fix it", SHA, "=> missing", "=> h * w", Some(1)),
            (
                "a signature",
                LIM,
                "twice(n: Int)",
                "twice(n: Int; k: Int)",
                Some(4),
            ),
            (
                "the signature back",
                LIM,
                "twice(n: Int; k: Int)",
                "twice(n: Int)",
                Some(4),
            ),
            ("a constant in a bound", LIM, "= 100", "= 50", Some(4)),
            (
                "a deprecated body",
                LIM,
                "  n * 2\n}\n\npub fn twice",
                "  n + n\n}\n\npub fn twice",
                Some(4),
            ),
            (
                "use what is deprecated",
                MAI,
                "limits.twice",
                "limits.doubled",
                Some(1),
            ),
            ("and not", MAI, "limits.doubled", "limits.twice", Some(1)),
            (
                "an unused import",
                SHA,
                "module app.shapes\n",
                "module app.shapes\n\nimport std.math\n",
                Some(4),
            ),
            ("no unused import", SHA, "\nimport std.math\n", "", Some(4)),
            ("layout only", MAI, "  let s =", "  let s  =", Some(1)),
            ("layout back", MAI, "  let s  =", "  let s =", Some(1)),
            (
                "break the syntax",
                MAI,
                "return shapes",
                "return ) shapes",
                None,
            ),
            ("mend it", MAI, "return ) shapes", "return shapes", Some(0)),
        ];
        let mut files = start();
        let mut saved = Vec::new();
        assert_eq!(same("cold", &|| build(&files), &mut saved), (4, 4));
        assert_eq!(same("no edit", &|| build(&files), &mut saved), (0, 0));
        for &(what, path, from, to, typed) in steps {
            edit(&mut files, path, from, to);
            let counts = same(what, &|| build(&files), &mut saved);
            if let Some(typed) = typed {
                assert_eq!(counts.0, typed, "files typed: {what}");
            }
            assert!(counts.1 <= 1, "files judged for format: {what}");
        }
        files.push((
            "src/extra/extra.agl".into(),
            "module app.extra\n\npub fn one() -> Int {\n  1\n}\n".into(),
        ));
        assert_eq!(same("add a file", &|| build(&files), &mut saved), (5, 1));
        files.pop();
        assert_eq!(same("remove it", &|| build(&files), &mut saved), (4, 0));
    });
}

/// Lowering alone, as `agl test` runs it, gains what the check does.
#[test]
fn a_lowering_types_only_what_an_edit_affects() {
    deep(|| {
        let mut files = start();
        let mut saved = Vec::new();
        let mut run = |files: &Files| {
            let mut cache = Cache::read(&saved);
            let (_, got) = lower_build_cached(build(files), Checks::All, &mut cache);
            let (_, want) = lower_build(build(files), Checks::All);
            assert!(got.is_some());
            assert!(format!("{got:?}") == format!("{want:?}"));
            reopened(&cache, &mut saved);
            cache.typed()
        };
        assert_eq!(run(&files), 4);
        assert_eq!(run(&files), 0);
        edit(
            &mut files,
            "src/limits/limits.agl",
            "  let r = n + n\n",
            "  let k = n\n  let r = k + n\n",
        );
        assert_eq!(run(&files), 1);
        assert_eq!(run(&files), 0);
        edit(
            &mut files,
            "src/limits/limits.agl",
            "fn twice(n: Int) -> Int {\n  let k = n\n",
            "fn twice(m: Int) -> Int {\n  let n = m\n  let k = n\n",
        );
        assert_eq!(run(&files), 4);
        assert_eq!(run(&files), 0);
    });
}

fn small(files: &[(&str, &str)]) -> Files {
    files
        .iter()
        .map(|(p, t)| (p.to_string(), t.to_string()))
        .collect()
}

/// Checks `files`, then edits `path` and checks again: the edit must
/// bring `code` into a file other than `path`, warm as from scratch.
fn far_error(files: &[(&str, &str)], path: &str, from: &str, to: &str, code: &str) {
    let mut files = small(files);
    let mut saved = Vec::new();
    same(code, &|| build(&files), &mut saved);
    edit(&mut files, path, from, to);
    let report = check_build(build(&files));
    assert!(
        report
            .files
            .iter()
            .any(|f| f.file.name() != path && f.diagnostics.iter().any(|d| d.code == code)),
        "{code}: {:?}",
        report
            .files
            .iter()
            .flat_map(|f| f.diagnostics.iter().map(|d| (f.file.name(), d.code)))
            .collect::<Vec<_>>()
    );
    same(code, &|| build(&files), &mut saved);
}

/// What a body holds can be an error in a file that did not change.
#[test]
fn a_body_edit_reaches_errors_in_kept_files() {
    deep(|| {
        far_error(
            &[
                ("src/go.agl", "module app\n\nfn go() -> Int {\n  1\n}\n"),
                (
                    "src/main.agl",
                    "module app\n\nlet nested: Int = go()\n\nfn use_it() -> Int {\n  nested\n}\n",
                ),
            ],
            "src/go.agl",
            "  1\n",
            "  nested\n",
            "type-constant-cycle-forbidden",
        );
        far_error(
            &[
                (
                    "src/f.agl",
                    "module app\n\nfn f<T>(x: T) -> Int {\n  let _ = x\n  return 1\n}\n",
                ),
                (
                    "src/e.agl",
                    "module app\n\nfn g<T>(x: T) -> Int {\n  f([x])\n}\n",
                ),
            ],
            "src/f.agl",
            "  let _ = x\n  return 1\n",
            "  g(x)\n",
            "type-instantiation-unbounded",
        );
        far_error(
            &[
                (
                    "src/a/a.agl",
                    "module app.a\n\n@noalloc\npub fn full<T>(x: T) -> Bool {\n  let _ = x\n  return true\n}\n",
                ),
                (
                    "src/main.agl",
                    "module app\n\nimport app.a\n\npub type Chain = { value: Int, next: Option<Chain> }\n\n@noalloc\npub fn boxed(c: Chain) -> Bool {\n  a.full(c)\n}\n",
                ),
            ],
            "src/a/a.agl",
            "  let _ = x\n  return true\n",
            "  Some(x).is_some()\n",
            "contract-allocation-forbidden",
        );
        far_error(
            &[
                (
                    "src/a/a.agl",
                    "module app.a\n\n@notrap\npub fn quiet() -> Int {\n  1\n}\n",
                ),
                (
                    "src/main.agl",
                    "module app\n\nimport app.a\n\n@notrap\npub fn caller() -> Int {\n  a.quiet()\n}\n",
                ),
            ],
            "src/a/a.agl",
            "@notrap\n",
            "",
            "contract-trap-forbidden",
        );
        // The report waits in the kept facts of `main` while the other file
        // has an error.
        far_error(
            &[
                ("src/go.agl", "module app\n\nfn go() -> Int {\n  nope\n}\n"),
                (
                    "src/main.agl",
                    "module app\n\nimport std.sql\n\n@notrap\npub fn caller(a: sql.Row; b: sql.Row) -> sql.Row {\n  a + b\n}\n",
                ),
            ],
            "src/go.agl",
            "  nope\n",
            "  1\n",
            "contract-trap-forbidden",
        );
        far_error(
            &[
                (
                    "src/a/a.agl",
                    "module app.a\n\nimport app.lib\n\npub fn helper() -> Int {\n  1\n}\n\npub type Pct = Int in 0..=lib.secret\n",
                ),
                (
                    "src/b/b.agl",
                    "module app.b\n\nimport app.a\n\npub fn f() -> a.Pct {\n  500\n}\n",
                ),
                (
                    "src/lib/lib.agl",
                    "module app.lib\n\nlet secret: Int = 100\n",
                ),
            ],
            "src/a/a.agl",
            "  1\n",
            "  lib.secret\n",
            "contract-refinement-not-proved",
        );
    });
}

/// A dependency's handles and bodies are part of what the root's files
/// were typed against.
#[test]
fn an_edit_in_a_dependency_checks_as_from_scratch() {
    deep(|| {
        let toml = |name: &str, deps: &str| {
            format!("[package]\nname = \"{name}\"\n\n[dependencies]\n{deps}")
        };
        let leaf = |name: &str, body: &str| {
            (
                toml(name, ""),
                format!("module {name}\n\npub fn v() -> Int {{\n{body}}}\n"),
            )
        };
        let make = |a_deps: &str, b_body: &str| {
            let root = PackageSource {
                manifest: toml("app", "a = { path = \"a\" }\nb = { path = \"b\" }\nc = { path = \"c\" }\n").into_bytes(),
                files: vec![(
                    "src/main.agl".into(),
                    b"module app\n\nimport a\nimport b\nimport c\n\npub fn all() -> Int {\n  a.go() + b.v() + c.v()\n}\n".to_vec(),
                )],
            };
            let packages = [
                ("a", (toml("a", a_deps), "module a\n\nimport x\nimport y\n\npub fn go() -> Int {\n  x.v() * 10 + y.v()\n}\n".to_string())),
                ("b", leaf("b", b_body)),
                ("c", leaf("c", "  2\n")),
            ];
            load_build(root, "/app", &mut |s, _| {
                let Source::Path(p) = s else { return None };
                let (_, (manifest, text)) = packages.iter().find(|(n, _)| n == p)?;
                Some(Loaded {
                    source: s.clone(),
                    package: PackageSource {
                        manifest: manifest.clone().into_bytes(),
                        files: vec![("src/m.agl".into(), text.clone().into_bytes())],
                    },
                    hash: None,
                })
            })
        };
        let (bc, cb) = (
            "x = { path = \"../b\" }\ny = { path = \"../c\" }\n",
            "x = { path = \"../c\" }\ny = { path = \"../b\" }\n",
        );
        assert!(lower_build(make(bc, "  1\n"), Checks::All).1.is_some());
        let mut saved = Vec::new();
        same("dependencies", &|| make(bc, "  1\n"), &mut saved);
        assert_eq!(same("no edit", &|| make(bc, "  1\n"), &mut saved).0, 0);
        same("handles swapped", &|| make(cb, "  1\n"), &mut saved);
        same(
            "a dependency's body",
            &|| make(cb, "  let one = 1\n  return one\n"),
            &mut saved,
        );
        same("an error there", &|| make(cb, "  missing\n"), &mut saved);
        same("fixed", &|| make(cb, "  3\n"), &mut saved);
    });
}

/// What a site proves of an invariant rests on the clause, in another file:
/// a kept proof must not outlive an edit of it (design 937).
#[test]
fn an_edit_of_an_invariant_judges_its_sites_again() {
    deep(|| {
        let mut files = small(&[
            (
                "src/spans/spans.agl",
                "module app.spans\n\npub type Span = { low: Int, high: Int }\n  ensures low <= high\n",
            ),
            (
                "src/main.agl",
                "module app\n\nimport app.spans\n\npub fn unit() -> spans.Span {\n  spans.Span(low: 0, high: 1)\n}\n\npub fn moved(s: mut spans.Span; to: Int) {\n  s.low = to\n}\n",
            ),
        ]);
        let mut saved = Vec::new();
        same("the start", &|| build(&files), &mut saved);
        assert_eq!(same("no edit", &|| build(&files), &mut saved).0, 0);
        let spans = "src/spans/spans.agl";
        edit(
            &mut files,
            spans,
            "low <= high",
            "low + 1 < high || low == high * high",
        );
        same("no longer proved", &|| build(&files), &mut saved);
        edit(
            &mut files,
            spans,
            "low + 1 < high || low == high * high",
            "low > high",
        );
        same("now false", &|| build(&files), &mut saved);
        edit(&mut files, spans, "low > high", "low > missing");
        same("an error in the clause", &|| build(&files), &mut saved);
        edit(&mut files, spans, "low > missing", "low <= high");
        same("fixed", &|| build(&files), &mut saved);
        assert!(lower_build(build(&files), Checks::All).1.is_some());
    });
}

/// A release takes the same kept results as a plain build, and leaves its
/// checks out all the same (design 956). Neither checks the `ensures` that
/// is proved, fresh or kept (design 1092).
#[test]
fn a_release_lowered_from_the_cache_leaves_checks_out() {
    deep(|| {
        let files = small(&[(
            "src/main.agl",
            "module app\n\ntype Span = { low: Int, high: Int }\n  ensures low <= high\n\nfn half(n: Int) -> Int\n  requires n > 10\n{\n  n / 2\n}\n\npub fn width(n: Int) -> Int\n  requires n > 0\n  ensures result > 0\n  ensures n <= 9223372036854775807\n{\n  let s = Span(low: n, high: half(n))\n  return s.high - s.low\n}\n",
        )]);
        let mut saved = Vec::new();
        same("the start", &|| build(&files), &mut saved);
        assert_eq!(same("no edit", &|| build(&files), &mut saved).0, 0);
        let mut cache = Cache::read(&saved);
        let mut clauses = |checks| {
            let program = lower_build_cached(build(&files), checks, &mut cache).1;
            let program = program.expect("the package is clean");
            let contracts = program.funcs.iter().filter_map(|f| f.contract.as_ref());
            contracts.map(|c| c.requires.len() + c.ensures.len()).sum()
        };
        let counts: [usize; 2] = [clauses(Checks::All), clauses(Checks::Release)];
        assert_eq!(counts, [4, 1]);
    });
}

/// What a clause reads or allocates is an error in the kept file of a
/// constant or a marked function that runs it.
#[test]
fn an_edit_of_an_invariant_reaches_errors_in_kept_files() {
    deep(|| {
        far_error(
            &[
                (
                    "src/span.agl",
                    "module app\n\npub type Span = { low: Int, high: Int }\n  ensures low <= high\n",
                ),
                (
                    "src/main.agl",
                    "module app\n\nfn made(n: Int) -> Span {\n  Span(low: n, high: 9)\n}\n\nlet nested: Int = made(3).low\n",
                ),
            ],
            "src/span.agl",
            "low <= high",
            "low <= high + nested",
            "type-constant-cycle-forbidden",
        );
        far_error(
            &[
                (
                    "src/spans/spans.agl",
                    "module app.spans\n\npub type Names = { first: String, last: String }\n  ensures first != last\n",
                ),
                (
                    "src/main.agl",
                    "module app\n\nimport app.spans\n\n@noalloc\npub fn made(first: String; last: String) -> spans.Names {\n  spans.Names(first: first, last: last)\n}\n",
                ),
            ],
            "src/spans/spans.agl",
            "first != last",
            "f\"{first}.\" != last",
            "contract-allocation-forbidden",
        );
    });
}

/// A dependency that stops at its syntax says nothing of the root's
/// results: those a signature edit left behind still go.
#[test]
fn a_broken_dependency_does_not_keep_what_the_root_left_behind() {
    deep(|| {
        let make = |name: &str| {
            let root = PackageSource {
                manifest: format!("{MANIFEST}\n[dependencies]\nbad = {{ path = \"bad\" }}\n")
                    .into_bytes(),
                files: vec![(
                    "src/main.agl".into(),
                    format!("module app\n\npub fn {name}(n: Int) -> Int {{\n  n + 1\n}}\n")
                        .into_bytes(),
                )],
            };
            load_build(root, "/app", &mut |s, _| {
                Some(Loaded {
                    source: s.clone(),
                    package: PackageSource {
                        manifest: b"[package]\nname = \"bad\"\n".to_vec(),
                        files: vec![("src/m.agl".into(), b"module bad\n\nfn (\n".to_vec())],
                    },
                    hash: None,
                })
            })
        };
        let mut saved = Vec::new();
        assert_eq!(same("cold", &|| make("f0"), &mut saved).0, 1);
        assert_eq!(same("no edit", &|| make("f0"), &mut saved).0, 0);
        let first = saved.len();
        for name in ["f1", "f2", "f3", "f4"] {
            assert_eq!(same(name, &|| make(name), &mut saved).0, 1);
            assert_eq!(saved.len(), first, "after {name}");
        }
    });
}

/// While the root does not parse, its results are kept as they were, and
/// those of its dependencies do not pile up beside them.
#[test]
fn a_broken_root_does_not_keep_each_edit_of_a_dependency() {
    deep(|| {
        let make = |root: &str, name: &str| {
            let src = PackageSource {
                manifest: format!("{MANIFEST}\n[dependencies]\ndep = {{ path = \"dep\" }}\n")
                    .into_bytes(),
                files: vec![("src/main.agl".into(), root.as_bytes().to_vec())],
            };
            let dep = format!("module dep\n\npub fn {name}() -> Int {{\n  1\n}}\n").into_bytes();
            load_build(src, "/app", &mut |s, _| {
                Some(Loaded {
                    source: s.clone(),
                    package: PackageSource {
                        manifest: b"[package]\nname = \"dep\"\n".to_vec(),
                        files: vec![("src/m.agl".into(), dep.clone())],
                    },
                    hash: None,
                })
            })
        };
        let whole = "module app\n\nfn one() -> Int {\n  1\n}\n";
        let broken = "module app\n\nfn (\n";
        let mut saved = Vec::new();
        same("cold", &|| make(whole, "f0"), &mut saved);
        let first = saved.len();
        for name in ["f1", "f2", "f3", "f4"] {
            same(name, &|| make(broken, name), &mut saved);
            assert!(saved.len() <= first + 64, "{} after {name}", saved.len());
        }
        assert_eq!(same("mended", &|| make(whole, "f0"), &mut saved).0, 0);
    });
}

/// A file's doc examples are checked as a unit of their own, whose lines
/// stand where the file's do.
#[test]
fn a_body_edit_beside_a_doc_example_types_the_file_and_its_example() {
    deep(|| {
        let mut files = start();
        edit(
            &mut files,
            "src/limits/limits.agl",
            "pub fn twice",
            "/// Two of `n`.\n///\n/// ```\n/// t.equal(twice(2), want: 4)\n/// ```\npub fn twice",
        );
        assert!(check_build(build(&files)).is_clean());
        let mut saved = Vec::new();
        same("cold", &|| build(&files), &mut saved);
        edit(
            &mut files,
            "src/limits/limits.agl",
            "  let r = n + n\n",
            "  let k = n\n  let r = k + n\n",
        );
        assert_eq!(same("grown", &|| build(&files), &mut saved).0, 2);
    });
}

/// A run that lowers does not judge layout, so what it keeps must not
/// silence the check.
#[test]
fn a_lowering_keeps_nothing_that_hides_a_format_diagnostic() {
    deep(|| {
        let mut files = start();
        edit(
            &mut files,
            "src/main.agl",
            "limits.twice(n)",
            "limits.twice(Int(n))",
        );
        let mut cache = Cache::default();
        lower_build_cached(build(&files), Checks::All, &mut cache);
        let mut saved = Vec::new();
        let mut cache = reopened(&cache, &mut saved);
        assert!(!saved.is_empty());
        let warm = check_build_cached(build(&files), &mut cache);
        assert_eq!(said(&warm), said(&check_build(build(&files))));
        assert_eq!(cache.typed(), 4);
        // What the check keeps does stand for the lowering.
        let mut cache = reopened(&cache, &mut saved);
        lower_build_cached(build(&start()), Checks::All, &mut cache);
        assert!(cache.typed() <= 1, "typed {}", cache.typed());
    });
}

#[test]
fn a_damaged_cache_is_no_cache() {
    deep(|| {
        let files = start();
        let mut cache = Cache::default();
        let want = said(&check_build_cached(build(&files), &mut cache));
        let whole = cache.write().expect("something to keep");
        let checked = |bytes: &[u8]| {
            let mut cache = Cache::read(bytes);
            let got = said(&check_build_cached(build(&files), &mut cache));
            assert_eq!(got, want);
            cache.typed()
        };
        assert_eq!(checked(&whole), 0);
        let step = (whole.len() / 64).max(1);
        for at in (0..whole.len()).step_by(step) {
            assert_eq!(
                checked(whole.get(..at).unwrap_or_default()),
                4,
                "cut at {at}"
            );
            let mut bad = whole.clone();
            if let Some(b) = bad.get_mut(at) {
                *b ^= 0x41;
            }
            assert_eq!(checked(&bad), 4, "flipped at {at}");
        }
        let mut longer = whole.clone();
        longer.push(0);
        assert_eq!(checked(&longer), 4, "a byte too many");
    });
}

fn walk(dir: &Path, name: &dyn Fn(&Path) -> bool, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, name, out);
        } else if name(&p) {
            out.push(p);
        }
    }
}

fn package(dir: &Path) -> Option<PackageSource> {
    let manifest = std::fs::read(dir.join("agl.toml")).ok()?;
    let mut paths = Vec::new();
    for sub in ["src", "spec"] {
        walk(
            &dir.join(sub),
            &|p| p.extension().is_some_and(|x| x == "agl"),
            &mut paths,
        );
    }
    let mut files = Vec::new();
    for p in paths {
        let rel = p.strip_prefix(dir).ok()?.to_str()?.to_string();
        if agl_check::is_source_path(&rel) {
            files.push((rel, std::fs::read(&p).ok()?));
        }
    }
    Some(PackageSource { manifest, files })
}

fn disk_build(dir: &Path, root: PackageSource) -> Build {
    load_build(root, &dir.to_string_lossy(), &mut |s, _| {
        let Source::Path(rel) = s else { return None };
        Some(Loaded {
            source: s.clone(),
            package: package(&dir.join(rel))?,
            hash: None,
        })
    })
}

/// `text` with `line` put first in its first function body that is not a
/// deprecated function's.
fn grown(text: &str, line: &str) -> Option<String> {
    let mut deprecated = false;
    let mut at = 0;
    for l in text.split_inclusive('\n') {
        at += l.len();
        let t = l.trim_start();
        if t.starts_with("@deprecated") {
            deprecated = true;
        } else if (t.starts_with("fn ") || t.starts_with("pub fn ")) && l.ends_with("{\n") {
            if !deprecated {
                return Some(format!("{}{line}{}", text.get(..at)?, text.get(at..)?));
            }
            deprecated = false;
        }
    }
    None
}

/// Packages that test a limit and take tens of milliseconds or more each
/// time they are checked; what they hold adds nothing to these edits.
const SLOW: &[&str] = &[
    "0058-instances-per-package",
    "0071-refinement-chain-128-levels",
    "1012-find-cause-nested-past-instance-limit",
    "1013-find-cause-provisional-past-instance-limit",
    "1014-past-instances-per-declaration",
    "1015-past-instances-per-package",
    "1023-past-type-argument-depth",
    "1038-find-cause-past-instance-limit",
    "1039-codecs-past-limit",
    "1040-bound-call-ring-past-search",
    "1316-refinement-cycle-through-type-argument",
    "1341-refinement-chain-too-deep-at-use-other-file",
];

/// Every conformance package of several files, its files edited in turn.
fn corpus(part: usize) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance");
    let mut manifests = Vec::new();
    walk(&root, &|p| p.ends_with("agl.toml"), &mut manifests);
    manifests.sort();
    let mut edits = 0;
    for m in manifests.iter().skip(part).step_by(4) {
        let dir = m.parent().expect("a directory");
        if SLOW.iter().any(|s| dir.ends_with(s)) {
            continue;
        }
        let Some(src) = package(dir).filter(|s| s.files.len() > 1) else {
            continue;
        };
        let mut saved = Vec::new();
        same(
            &format!("{} cold", dir.display()),
            &|| disk_build(dir, src.clone()),
            &mut saved,
        );
        for i in 0..src.files.len() {
            for line in ["  // grown\n", "  let _ = 1\n"] {
                let mut src = src.clone();
                let Some((path, bytes)) = src.files.get_mut(i) else {
                    continue;
                };
                let Some(text) = std::str::from_utf8(bytes).ok().and_then(|t| grown(t, line))
                else {
                    continue;
                };
                *bytes = text.into_bytes();
                let what = format!("{} {path} {line:?}", dir.display());
                // From the cold cache each time, so each edit meets the
                // kept results of the package as written.
                let mut saved = saved.clone();
                same(&what, &|| disk_build(dir, src.clone()), &mut saved);
                edits += 1;
            }
        }
    }
    assert!(edits > 50, "only {edits} edits");
}

#[test]
fn corpus_edits_check_as_from_scratch_1() {
    deep(|| corpus(0));
}

#[test]
fn corpus_edits_check_as_from_scratch_2() {
    deep(|| corpus(1));
}

#[test]
fn corpus_edits_check_as_from_scratch_3() {
    deep(|| corpus(2));
}

#[test]
fn corpus_edits_check_as_from_scratch_4() {
    deep(|| corpus(3));
}
