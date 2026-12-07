//! Interpreter work pinned by counts, not by time (#370): a `mut self`
//! member changes a collection in place, and a chain of `chain`s costs
//! linear pulls (#123, #133). Its own test binary, so no other test's runs
//! share the process-wide counts.

// reason: a test reports a failure by panicking.
#![allow(clippy::panic, clippy::expect_used)]

use agl_check::PackageSource;
use agl_interp::{STACK_SIZE, run_tests, work_probe};

const MANIFEST: &str = "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2027\"\n";

#[test]
fn collections_grow_in_place_and_chains_pull_linearly() {
    std::thread::Builder::new()
        .stack_size(STACK_SIZE)
        .spawn(check)
        .expect("a thread")
        .join()
        .expect("no panic");
}

fn check() {
    // A loop of `push` and `insert` on locals copies no buffer per pass:
    // the copies it makes do not grow with the passes.
    let grow = |n: usize| {
        format!(
            "module app\n\nfn test_grow(t: Test) {{\n  var xs: List<Int> = []\n  var m: Map<Int, Int> = Map.from([])\n  var s: Set<Int> = Set.from([])\n  for i in Seq.range(from: 0, to: {n}) {{\n    xs.push(i)\n    m.insert(i, i)\n    s.insert(i)\n  }}\n  t.equal(xs.len() + m.len() + s.len(), want: {})\n}}\n",
            3 * n
        )
    };
    let few = work(&grow(10)).0;
    let many = work(&grow(5_000)).0;
    assert_eq!(few, many, "10 passes copy {few} buffers, 5,000 copy {many}");

    // A `for` over a list whose body grows that list copies it once, at
    // its first push, however long it is: the loop reads its snapshot in
    // place and the variable then owns its own buffer.
    let grow_in_loop = |n: usize| {
        format!(
            "module app\n\nimport std.list\n\nfn test_grow(t: Test) {{\n  var xs = list.repeat(1, count: {n})\n  for x in xs {{\n    xs.push(x)\n  }}\n  t.equal(xs.len(), want: {})\n}}\n",
            2 * n
        )
    };
    let few = work(&grow_in_loop(10)).0;
    let many = work(&grow_in_loop(5_000)).0;
    assert!(
        few == 1 && many == 1,
        "10 items copy {few} buffers, 5,000 copy {many}"
    );

    // `s = s.chain(..)` nests to the left; a pull costs the same however
    // deep (IN-G1), so eight times the links cost about eight times the
    // pulls, not sixty-four.
    let chain = |k: usize| {
        format!(
            "module app\n\nfn test_chain(t: Test) {{\n  var s: Seq<Int> = Seq.empty()\n  for i in Seq.range(from: 0, to: {k}) {{\n    s = s.chain(Seq.repeat(i).limit(1))\n  }}\n  t.equal(s.count(), want: {k})\n}}\n"
        )
    };
    let small = work(&chain(500)).1;
    let big = work(&chain(4_000)).1;
    assert!(small > 0, "the pulls are counted");
    assert!(
        big <= 8 * small * 3 / 2,
        "500 links cost {small} pulls, 4,000 cost {big}"
    );
}

/// The copies and pulls one passing run of `test` costs.
fn work(test: &str) -> (usize, usize) {
    let src = PackageSource {
        manifest: MANIFEST.as_bytes().to_vec(),
        files: vec![
            ("src/main.agl".to_string(), b"module app\n".to_vec()),
            ("src/main_test.agl".to_string(), test.as_bytes().to_vec()),
        ],
    };
    let (report, program) = agl_check::lower_package(src);
    let program = program.unwrap_or_else(|| panic!("{report:?}"));
    let (copies, pulls) = work_probe();
    let run = run_tests(&program, None);
    assert!(
        run.failed() == 0 && !run.results.is_empty(),
        "{}",
        run.summary()
    );
    let (copies_after, pulls_after) = work_probe();
    (copies_after - copies, pulls_after - pulls)
}
