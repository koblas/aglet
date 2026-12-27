//! The `conformance/run/` suite in an interpreter that always copies
//! (DOC-SPEC 15, "Memory safety is a property of the runtime", requirement
//! 2; design 940): under `agl_interp::always_copy` no value shares storage
//! and none is updated in place, and every case must still give its
//! `stdout`, `stderr`, `status` and `trace.json`. `sim_suite` compares the
//! normal interpreter and the compiled build with the same files, so a
//! change made through a second name shows here as a difference.
//!
//! The suite has no skip list, and never writes the files, whatever
//! `UPDATE_EXPECT` says. It lifts the heap limit, since the copies spend
//! bytes the limit counts (decision MS-5). It also checks the mode itself:
//! no case may clone or write storage that already has a second owner, and
//! the suite must have made copies.
//!
//! A test binary of its own, with one test: the mode is the process's, and
//! has no way back. A release build of the interpreter has no such mode, so
//! there is nothing to run under `cargo test --release`.

// reason: a test harness; a failed setup step should stop the test.
#![allow(clippy::panic, clippy::expect_used, clippy::unwrap_used)]
#![cfg(debug_assertions)]

use std::path::{Path, PathBuf};

use agl::driver;
use agl_check::PackageSource;

#[test]
fn copy_suite() {
    // Before anything loads: a load may evaluate constants.
    agl_interp::always_copy();
    each_write_copies();
    no_step_of_a_walk_copies();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/run");
    let mut cases: Vec<PathBuf> = std::fs::read_dir(root)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    cases.sort();
    assert!(!cases.is_empty(), "no conformance/run cases");
    let mut failures = Vec::new();
    for case in cases {
        let name = case.file_name().unwrap().to_string_lossy().into_owned();
        let misses = agl_interp::copy_probe().1;
        // Lowering and the evaluator recurse: the stack `agl` gives them.
        let job = std::thread::Builder::new()
            .stack_size(agl_interp::STACK_SIZE)
            .spawn(move || check(&case))
            .unwrap();
        let wrong = job.join().unwrap_or_else(|_| vec!["panicked".into()]);
        failures.extend(wrong.iter().map(|w| format!("{name}: {w}")));
        let missed = agl_interp::copy_probe().1 - misses;
        if missed > 0 {
            failures.push(format!(
                "{name}: {missed} clones or writes of storage that had a second owner"
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} failures of conformance/run when always copying:\n{}",
        failures.len(),
        failures.join("\n")
    );
    assert!(agl_interp::copy_probe().0 > 0, "the mode copied nothing");
}

/// Every way a program writes to storage copies it first, even storage no
/// other name shares. No output can show a write that does not, so the
/// copies are counted: how many one pass of a loop makes that does the
/// write and nothing else that copies.
fn each_write_copies() {
    let writes = [
        ("a list member", "xs.push(i)", 1),
        ("a map member", "m.insert(i % 3, i)", 1),
        ("a set member", "s.insert(i)", 1),
        (
            "any entry of a map",
            "if i >= 0 {\n      let _ = big.pop()\n    }",
            1,
        ),
        (
            "any item of a set",
            "if i >= 0 {\n      let _ = many.pop()\n    }",
            1,
        ),
        ("an item", "let _ = ys.update(0, fn(mut y) { y = i })", 1),
        (
            "a map's value",
            "let _ = ms.update(0, fn(mut v) { v = i })",
            1,
        ),
        ("every item", "ys.update_all(fn(mut y) { y = i })", 1),
        (
            "every value of a map",
            "ms.update_all(fn(k, mut v) { v = i + k })",
            1,
        ),
        // The record, whose copy copies the tree in it, then the tree.
        (
            "a sorted map's value",
            "let _ = os.update(0, fn(mut v) { v = i })",
            3,
        ),
        // The id; the record, with its entries, the one entry and its
        // `Option`; those three again, to change; and the `Option`.
        (
            "a slot's item",
            "let _ = ts.update(id, fn(mut v) { v = i })",
            9,
        ),
        // The record, with its entries, the one entry, its `Option`, the pair
        // in that and the index; the first four again; and the last two.
        (
            "an `Lru`'s value",
            "let _ = us.update(0, fn(mut v) { v = i })",
            12,
        ),
        ("a field", "p.n = i", 1),
        // The outer record holds the inner one, which its copy copies too,
        // before the inner one is written.
        ("a field of a field", "q.p.n = i", 3),
        // Out of its place and back into it: a write of the record each.
        ("a `mut` field", "set(mut p.n, to: i)", 2),
    ];
    for (what, write, want) in writes {
        let copies = |passes: usize| {
            let test = format!(
                "module app\n\nimport std.collections\n\ntype P = {{ n: Int }}\n\ntype Q = {{ p: P }}\n\nfn test_write(t: Test) {{\n  var xs: List<Int> = []\n  var m: Map<Int, Int> = Map.from([])\n  var s: Set<Int> = Set.from([])\n  var ys = [0]\n  var many = Seq.range(from: 0, to: 200).to_set()\n  var big = Map.from(many.to_list().zip(many.to_list()))\n  var ms = Map.from([(0, 0)])\n  var os = collections.SortedMap.from([(0, 0)])\n  var ts: collections.Slots<Int> = collections.Slots.empty()\n  let id = ts.insert(0)\n  var us: collections.Lru<Int, Int> = collections.Lru.sized(1)\n  let _ = us.insert(0, 0)\n  var p = P(0)\n  var q = Q(P(0))\n  for i in Seq.range(from: 0, to: {passes}) {{\n    {write}\n  }}\n  t.equal(xs.len() + m.len() + s.len() + p.n + q.p.n + ys.len() + ms.len() + os.len() + us.len() + big.len() + many.len() > 0 && ts.has(id), want: true)\n}}\n"
            );
            copies_of(&test)
        };
        let per_pass = (copies(110) - copies(10)) / 100;
        assert_eq!(per_pass, want, "copies a pass makes to write {what}");
    }
}

/// A walk reads one storage from its first item to its last: the mode
/// copies it for each name the walk is given, and a step copies nothing.
fn no_step_of_a_walk_copies() {
    let walks = [
        (
            "a `Heap`",
            "  let c = collections.Heap.from(Seq.range(from: 0, to: 200).to_list())\n",
        ),
        (
            "an `Lru`",
            "  var c: collections.Lru<Int, Int> = collections.Lru.sized(200)\n  for i in 0..<200 {\n    let _ = c.insert(i, i)\n  }\n",
        ),
    ];
    for (what, made) in walks {
        let copies = |steps: usize| {
            let test = format!(
                "module app\n\nimport std.collections\n\nfn test_walk(t: Test) {{\n{made}  t.equal(c.seq().limit({steps}).count(), want: {steps})\n}}\n"
            );
            copies_of(&test)
        };
        assert_eq!(
            copies(110),
            copies(10),
            "copies made to walk 110 items of {what}, and 10"
        );
    }
}

/// The copies the mode makes to run the test file `test`.
fn copies_of(test: &str) -> usize {
    let manifest = "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2027\"\n";
    let src = PackageSource {
        manifest: manifest.into(),
        files: vec![
            (
                "src/main.agl".into(),
                "module app\n\npub fn set(n: mut Int; to: Int) {\n  n = to\n}\n".into(),
            ),
            ("src/main_test.agl".into(), test.into()),
        ],
    };
    let job = move || {
        let (report, program) = agl_check::lower_package(src);
        let program = program.unwrap_or_else(|| panic!("{report:?}"));
        let before = agl_interp::copy_probe().0;
        let run = agl_interp::run_tests(&program, None);
        assert!(
            run.failed() == 0 && !run.results.is_empty(),
            "{}",
            run.summary()
        );
        agl_interp::copy_probe().0 - before
    };
    std::thread::Builder::new()
        .stack_size(agl_interp::STACK_SIZE)
        .spawn(job)
        .unwrap()
        .join()
        .unwrap()
}

/// Runs `case`; what differs from its files.
fn check(case: &Path) -> Vec<String> {
    let read = |file: &str| std::fs::read_to_string(case.join(file));
    let seed = read("seed").expect("a `seed`");
    let seed = seed.trim().parse().expect("a number in `seed`");
    let args: Vec<String> = read("args")
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect();
    let (report, prog) = match driver::load(case, driver::Checks::All) {
        Ok(lowered) => lowered,
        Err(e) => return vec![format!("does not load: {e:?}")],
    };
    let limits = agl_interp::Limits {
        heap: usize::MAX,
        ..report.limits
    };
    let end = agl_interp::run_main_simulated(&prog, &args, limits, seed);
    let mut wrong = Vec::new();
    for (file, got) in [
        ("stdout", end.stdout),
        ("stderr", end.stderr),
        ("status", format!("{}\n", end.status)),
        ("trace.json", end.trace),
    ] {
        // A missing file is a failure: `sim_suite` writes it.
        let want = read(file).unwrap_or_else(|e| format!("(no file: {e})\n"));
        if want != got {
            wrong.push(format!(
                "{file} differs\n--- expected\n{want}--- actual\n{got}"
            ));
        }
    }
    wrong
}
