# 037: Doc-comment examples and `t.forall`

**Implements:** DOC-SPEC (rev 493) 2 (doc comments: "fenced examples in it run as tests"), 12
("Tests": the example row, `t.forall`, generators, shrinking, seeds, SplitMix64 draws), 14
(`agl test --seed`). **Issues:** #37 (TS-O3), #102 (TS-O1b, part). **Pitfalls:** INV-5, INV-7.
**Status:** built

The number comes from #37; note `037-simulated-io.md` predates issue numbering and is a
different note. Cite this one by its full file name.

## Scope

1. **Doc examples (#37, whole).** A fenced example in a `///` comment on an item of a shipped
   source file is checked as the body of a test function, with `t: Test` in scope, and runs
   under `agl test` like any test.
2. **`t.forall<T>(body)` (#102, core).** Generators derived from `T`, respecting `Int`, `Float`
   and `len` refinements; 100 runs; shrinking a failure; printing it with its seed; replay with
   `agl test --seed n`.

**Deferred to #427 (TS-O1c):** contract-generated tests and E0830 (TS-5 stands;
E0830 stays unregistered), interface law tests, and generators for `Map`, `Set`, `json.Value`,
error unions, `matching` refinements and any other codec this slice does not generate. #428
(TS-O3b): `agl fmt` formatting example bodies and E0010 on them (INV-8 for code
inside comments). Until then such a
`t.forall<T>` fails its test as not built (`FailureKind::NotBuilt`, "generators for `Map<…>`"),
which keeps `test/1003-not-built-yet` meaningful.

## Design

### Doc examples (crates `agl-syntax`, `agl-check`)

- **Extractor** `agl-check/src/doc_examples.rs`: walks each parsed source unit of the package
  (shipped, unit test, spec and integration files alike) and finds, for every item, member, field and variant, the `DocComment` tokens that
  attach to it (P-10). A fence opens on a line whose text after `///` and one optional space is
  exactly ```` ``` ```` (one spelling, INV-8), and closes at the next such line, or at the end of
  the doc comment when none follows (an unclosed example still runs, so none goes unrun in
  silence). A fence with an info string (```` ```text ````, ```` ```agl ````) is prose and its
  closing ```` ``` ```` pairs with it: the only way to show non-example code.
- **Synthetic unit.** Per source file with examples, one extra unit, same
  module, of the original's kind when that is a test kind, else `UnitTest` (so an example in an
  integration test file runs only under `--integration`), same path, whose text is the original's with every byte blanked to a space (newlines
  kept) except: the `module` line and the `import` lines, kept as written; each example line, with
  its `///` and the one space after it blanked; the opening fence line replaced by
  `fn test_<n>_example(t: Test) {` and the closing one (or, unclosed, a `}` appended after the
  comment's last line) by `}`. So every line:col in the synthetic text is the same line:col in
  the original, and a diagnostic needs no remapping. A diagnostic inside the header (none is
  expected) is moved to column 1 of the fence line. `<n>` is a per-module counter chosen so the
  name is unused in the module. Each example is parsed on its own (the wrapper's braces are
  added after parsing its body, or each example is its own synthetic unit), so an unbalanced `{`
  in one example cannot swallow the next.
- **Diagnostics** of the synthetic unit are merged into the original file's `FileReport`, sorted
  with its own; the formatter's rewrites are dropped for synthetic units. Imports: the synthetic
  unit reports no E0162, and a use inside an example counts as a use of the original's import,
  so the original's E0162 (and its safe fix) fires only for an import no example uses either.
  `std.testing` cannot be imported by a shipped file (E0820), so a shipped file's examples cannot
  use it (recorded).
- **Cascades suppressed:** when the documented item's own declaration has errors, its examples
  are not checked (its errors are the root cause); an error in an example never adds E0161/E0162
  in the original.
- **Runs in every mode.** `agl check`, `agl test` and `agl fmt` all check examples, so a broken
  example fails `agl check` (no package in the repo has a fenced doc example today).
- **Name.** The runner prints `<module>.<item>.example_<k>`, `k` from 1 per item in source order;
  a member is `<Type>.<member>`. `TestFn.name` carries it.
- **Wrapper returns nothing.** `?` in an example is rejected as in any function returning `()`.

### `t.forall` (crates `agl-ir`, `agl-check`, `agl-interp`)

- **IR.** `TestOp::Forall(CodecId)`; the codec of `T` from `lower/codec.rs::codec`. When
  `codec::unbuilt` or the generator table (below) says `T` cannot be generated, the call lowers as
  not built, naming the type. The builder first confirms `codec()` describes every `Data` type
  this slice generates, not only `Json` ones; a gap is reported, not patched around.
- **Interp.** `eval.rs` gains one dispatch arm; everything else is a new module
  `agl-interp/src/forall.rs` (`impl Interp`): the run loop, generation, shrinking. Values are built
  only with existing constructors (`Value::data`, `Value::list`, …). No edit to `value.rs`,
  `natives/coll.rs`, `natives/json.rs`, `seq.rs`.
- **Stream.** Each test gets a generator stream, SplitMix64 seeded as `split` seeds a child: with
  the first output of SplitMix64(test seed), where the test seed is the `--seed`/`--explore`
  seed of the run (SD-1/SD-2). It is separate from the scheduler's and `Rand`'s, so existing
  seeded cases keep their draws, and does not repeat `Rand`'s outputs. Successive `t.forall` calls in one test draw from it in
  order. Draws follow DOC-SPEC 12 / SM-4 exactly: unbiased `int(low, high)`, float = top 53 bits
  × 2⁻⁵³, `bool` = `int(0, 1) == 1`.
- **Edges (DOC-SPEC 4, "include its smallest and largest values").** Runs 0 and 1 are fixed:
  every numeric leaf takes its smallest (run 0) and largest (run 1) value in the type's range ∩
  refinement, and every length its smallest. Unrefined `Float`'s order is total (NaN largest), so
  run 0 gives `-inf`, run 1 `NaN`, and run 2 gives `+inf`; runs 2 on (3 on for `Float`) draw.
- **Size.** Run `k` (0 to 99) has size `s = k`. Generation per codec:
  | Codec | Value |
  | --- | --- |
  | `Unit`, `Bool` | `()`; `bool` |
  | `Int(ty)` | Range = type range ∩ refinement. With `int(0, 9) == 0` an edge (low, high, or 0 when in range, by `int(0, 2)`), else uniform in range ∩ `[-(s²+s), s²+s]`; when that window is empty, uniform in `[low, low + s² + s] ∩ range` |
  | `Float(ty)` | Drawn runs finite. Range ∩ refinement (exclusive high respected); `low + f·(high − low)` over range ∩ `[-(s²+s), s²+s]`, same edge rule. `Float32` rounded, then clamped into range |
  | `Str` | Length `int(0, min(s, 20))` clipped to a `len` refinement; each scalar `int(32, 126)` as ASCII, except `int(0, 9) == 0` picks from a fixed list of 8 non-ASCII scalars (`é`, `ß`, `中`, `😀`, …) |
  | `Bytes` | Length as `Str`; each byte `int(0, 255)` |
  | `Instant`, `Duration` | Nanoseconds as `Int` within the type's range |
  | `List(c)` | Length `int(0, min(s, 10))` clipped to `len`; items at size `s / 2` |
  | `Tuple`, `Record`, `Newtype` | Each part in order at size `s` |
  | `Option` | `None` when `int(0, 3) == 0`, else `Some` |
  | `Sum` | Variant `int(0, v−1)`; at depth ≥ 8 only variants with the fewest fields reachable without recursion; fields at size `s / 2` |
  | `Refine{base, check}` | The base's generator with the refinement's bounds pushed down; the value is then checked with `check` (a guard; bounds make it hold) |
  | opaque types | generated like their structure: `Data` grants test generation to every module (DOC-SPEC 6); only the JSON codec is held to the home module |
  | `Map`, `Set`, `Value`, `Matching`, error unions | not built (deferred) |
- **Runs.** Each run gets its own `Test` (DOC-SPEC 12): a fresh handle whose `io` is a fresh
  simulated world seeded with the next output of the generator stream, drawn before the value.
  A shrink run reuses the failing run's world seed, so only the value changes. If a fresh primary
  world cannot be made without touching DF-43's files, the run's world is a second world (as
  `t.simulated`, tasks refused) and that limit is recorded. A run fails when it added a report or
  ended in `Stop::Fail` or `Stop::Trap`; any other `Stop` (limits, deadlock, not built, internal)
  propagates. On the first failing run the loop stops and shrinks.
- **Shrinking.** Greedy: from the failing value, try candidates in order and move to the first
  that still fails, until none fails or 1 000 body runs are spent. Candidates: `Int` toward 0 (or
  the bound nearest 0) by halving the distance, then −1 step; `Float` to 0, its truncation, then
  halving; `Str`/`Bytes`/`List` drop the second half, the first half, then each single element,
  then shrink each element in turn; `Option` to `None`; `Sum` an earlier variant is not tried
  (no fields to draw), its fields shrink in order; tuples, records and newtypes shrink each part
  in order. Every candidate must pass the refinement check.
- **Report.** The minimal run is executed once more and its reports kept, followed by one report
  at the `t.forall` call: `t.forall: failed for <debug of value> after <n> shrinks`. The seed is
  printed once, by SD-1's line, which a test whose failure came from `t.forall` prints even at
  seed 0 (`TestResult` gains that flag). A `t.fail` or trap in the minimal run reports as it would
  in a test.

## Errors and recovery

No new diagnostic codes. Example code reports existing codes at their doc-comment positions,
one per root cause; a parse error in one example stops only that example's wrapper. Unknown fence
tags and unclosed fences report nothing. The interpreter never panics on a generator: every
missing codec is a not-built failure, a depth limit stops recursion, and draw arithmetic is
checked (i128 with saturation at the type's bounds).

## Spec gaps

TS-18 fence: bare ```` ``` ```` only; tagged fences are prose; unclosed runs to the comment's
end. TS-19 example name `<module>.<item>.example_<k>`; scope is a test file of the module with
the original file's imports, whose uses count for E0162; wrapper returns `()`, so `?` gets
the code it gets in any `()` function (pinned). TS-20 every source file's
examples run, in a test unit of the file's own kind; a package's dependencies are not in
`PackageSource`, so only its own files. TS-21 forall stream, edges, sizes, distributions,
shrink order, per-run world seed and the failure line, as above. TS-22 opaque types are
generated anywhere (`Data` grants generation; DOC-SPEC 6's forging rule is about `Json`).
SD-2 gets a note that generators now draw from the seed. TS-O1c names what is deferred.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `test/0061-doc-examples` | accepts | bare fences on a fn, a type, a field, a variant, a method, an interface member and an impl member; a `text` and an `agl` fence not run; an unclosed fence that runs; names `example_1/2`; private items in scope; an import used only by an example (no E0162); an example in a `_test.agl` helper's doc |
| `test/0062-forall-generated` | accepts | `t.forall` over `Int`, a refined `Int`, `Float`, `Bool`, `String` with `len`, a tuple, a record, a sum, an opaque type, `Option<List<Int>>`; checks that hold for every value (bounds respected); run independence: each run's `each.io` clock starts at 0 |
| `test/0063-forall-seed` | accepts | `--seed 7` and `--explore 2`: a forall that passes |
| `test/1041-doc-example-fails` | rejects | a failing `t.check`, a trap, and an unclosed fence's failure, reported at the doc-comment line |
| `test/1042-forall-shrinks` | rejects | `n < 100` over `Int` shrinks to `100`; a list property shrinks to one element; a refined `Int 10..=20` with `n < 15` shrinks to `15`; `Int8` with `n != -128` fails (edge run); `Float` with `x == x` passes and `x < 1e308` fails on `+inf`/`NaN`; shrink counts and seed 0 line shown |
| `test/1043-forall-seed-replay` | rejects | the same failure under `--seed 5` prints seed 5; under `--explore 3` one seed line |
| `check/1221-doc-example-type-error` | rejects | E0200 inside an example at its doc-comment position; a parse error in another example not swallowing a third; `?` in an example (its existing code); an import used by nothing (E0162 only once) |
| `check/0056-doc-examples-check` | accepts | examples using imports and private items check clean; `text` fence with invalid code is ignored |
| `test/1003-not-built-yet` | rejects (updated) | `t.forall<Map<String, Int>>` is not built |
- spec-reviewer (review, 97a3ff4b): fix-then-ship — 1 BLOCKER (wrapper break-out) and 6 MAJOR fixed in c21c9813; 3 MINOR fixed (cases). Round 2 (c21c9813): ship.
- rust-reviewer (review, 97a3ff4b): fix-then-ship — 3 MAJOR (eager O(n²) shrinking, shrink coverage, string-typed errors) and 3 MINOR fixed in c21c9813. Round 2 (c21c9813): ship; 1 MINOR deferred (#432).
