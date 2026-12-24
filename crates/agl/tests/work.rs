//! Interpreter work pinned by counts, not by time (#370): a `mut self`
//! member changes a collection in place, a chain of `chain`s costs linear
//! pulls (#123, #133), and `split_first` down a chain copies no queue per
//! step (IN-G3), a record update shares its base's list (#934), and a `Map`
//! or `Set` insert moves a bounded run of items (#377). Its own test binary, so no other test's runs share the
//! process-wide counts.

// reason: a test reports a failure by panicking.
#![allow(clippy::panic, clippy::expect_used)]

use agl_check::PackageSource;
use agl_interp::{STACK_SIZE, queue_probe, run_tests, shift_probe, work_probe};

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

    // A record update shares the list of its base: no buffer is copied,
    // however many updates there are, until a push changes one of them.
    let update = |change: &str, want: usize| {
        format!(
            "module app\n\ntype Config = {{ port: Int, tags: List<Int> }}\n\nfn test_update(t: Test) {{\n  let base = Config(port: 0, tags: [1, 2, 3])\n  var c = base\n  for i in 0..<100 {{\n    c = Config(port: i, ..c)\n  }}\n{change}  t.equal(c.tags.len(), want: {want})\n  t.equal(base.tags.len(), want: 3)\n}}\n"
        )
    };
    assert_eq!(work(&update("", 3)).0, 0, "an update copies no buffer");
    let first = work(&update("  c.tags.push(4)\n", 4)).0;
    let both = work(&update("  c.tags.push(4)\n  c.tags.push(5)\n", 5)).0;
    assert!(
        first == 1 && both == 1,
        "the first push after an update copies {first} buffers, two pushes {both}"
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

    // Walking that chain with `split_first` copies no queue per step: a
    // snapshot shares the sequences still to come (IN-G3), so eight times
    // the links copy about eight times the sequences, not sixty-four.
    let walk = |k: usize| {
        format!(
            "module app\n\nfn test_walk(t: Test) {{\n  var s: Seq<Int> = Seq.empty()\n  for i in Seq.range(from: 0, to: {k}) {{\n    s = s.chain(Seq.repeat(i).limit(1))\n  }}\n  var n = 0\n  var cur = s\n  while let Some((_, rest)) = cur.split_first() {{\n    n = n + 1\n    cur = rest\n  }}\n  t.equal(n, want: {k})\n}}\n"
        )
    };
    let small = queued(&walk(500));
    let big = queued(&walk(4_000));
    assert!(small > 0, "the queued sequences are counted");
    assert!(
        big <= 8 * small.max(500) * 3 / 2,
        "500 links copy {small} queued sequences, 4,000 copy {big}"
    );

    // An insert into or a remove from a `Map`, a `Set` or a sorted one moves
    // a bounded run of items, not every item after it (#377): under `2 * B`
    // per change, where `B = 64` is a chunk's cap in a sorted buffer,
    // however many items there are. Each run makes `n` changes: inserts at
    // the front, inserts all over, or removes at the front of a value built
    // in order (which moves nothing in a sorted buffer).
    let n = 5_000;
    let head = |ty: &str| match ty.contains('.') {
        true => "module app\n\nimport std.collections\n\n",
        false => "module app\n\n",
    };
    let run = |ty: &str, body: &str| {
        let kind = ty.split('<').next().unwrap_or(ty);
        let head = head(ty);
        format!(
            "{head}fn test_run(t: Test) {{\n  var c: {ty} = {kind}.from([])\n  for i in Seq.range(from: 0, to: {n}) {{\n    {body}\n  }}\n  t.equal(c.len(), want: {n})\n}}\n"
        )
    };
    let removes = |ty: &str, insert: &str, remove: &str| {
        let kind = ty.split('<').next().unwrap_or(ty);
        let head = head(ty);
        format!(
            "{head}fn test_run(t: Test) {{\n  var c: {ty} = {kind}.from([])\n  for i in Seq.range(from: 0, to: {n}) {{\n    c.insert({insert})\n  }}\n  for i in Seq.range(from: 0, to: {n}) {{\n    {remove}\n  }}\n  t.equal(c.len(), want: 0)\n}}\n"
        )
    };
    // 7,919 is prime and 5,000 is not a multiple of it: a permutation.
    let scrambled = "i * 7919 % 5000";
    let moved: Vec<(String, usize)> = [
        ("Map", "Set"),
        ("collections.SortedMap", "collections.SortedSet"),
    ]
    .iter()
    .flat_map(|(map, set)| {
        let (m, s) = (format!("{map}<Int, Int>"), format!("{set}<Int>"));
        [
            (
                format!("{map} front inserts"),
                run(&m, "c.insert(0 - i, i)"),
            ),
            (format!("{set} front inserts"), run(&s, "c.insert(0 - i)")),
            (
                format!("{map} scrambled inserts"),
                run(&m, &format!("c.insert({scrambled}, i)")),
            ),
            (
                format!("{set} scrambled inserts"),
                run(&s, &format!("c.insert({scrambled})")),
            ),
            (
                format!("{map} front removes"),
                removes(&m, "i, i", "t.equal(c.remove(i), want: Some(i))"),
            ),
            (
                format!("{set} front removes"),
                removes(&s, "i", "c.remove(i)"),
            ),
        ]
    })
    .map(|(what, test)| (what, shifted(&test)))
    .collect();
    assert!(
        moved.iter().all(|&(_, m)| m < n * 2 * 64),
        "items moved by {n} changes: {moved:?}"
    );
}

/// The items changes of a table or a sorted buffer move in one passing run.
fn shifted(test: &str) -> usize {
    let before = shift_probe();
    work(test);
    shift_probe() - before
}

/// The sequences chain cursors copy into queues in one passing run.
fn queued(test: &str) -> usize {
    let before = queue_probe();
    work(test);
    queue_probe() - before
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
