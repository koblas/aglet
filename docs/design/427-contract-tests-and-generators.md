# 427: Contract tests, E0830 and the remaining generators

**Implements:** DOC-SPEC (rev 510) 12 ("Contracts": generated argument sets, E0830; "Tests": the
contract row, generators "for every type that implements `Data`"), 6 (`Data` grants test
generation), 8 ("Capabilities and purity"), 14 (E0830 in the code table). **Issue:** #427 (TS-O1c, part).
**Pitfalls:** INV-5, INV-7. **Builds on:** `037-doc-examples-and-forall.md` (stream, edges,
sizes, shrinking; decision TS-21). **Status:** built

## Scope

1. **Contract tests.** For each qualifying function (below) the runner generates argument sets,
   keeps those that satisfy `requires`, calls the function and fails on any trap, an `ensures`
   `Contract` trap above all. Over 90% discarded is **E0830**.
2. **Generators for the rest of `Data`:** `Map`, `Set`, `json.Value`, error unions and
   `matching` refinements, each with shrinking. `t.forall` then covers every `Data` type.

**Deferred:** interface law tests, including the operator table's prose laws (#438): no law node exists in IR, and lowering a law per `impl` is a lowering slice of its own.

## Design

### Which functions (crate `agl-check`, `lower/`)

A function gets a contract test when all hold: it has at least one `ensures` clause; it is
declared in a shipped source file of the package (not a test, spec or integration file, not std);
it has no type parameters and is not in a generic `impl`; every parameter, the receiver
included, has a `Data` type (so the function is pure, DOC-SPEC 8, and every argument can be
generated; a handle parameter is pure but not `Data`, so its function is skipped). Top-level
functions and `impl` methods both count, private ones too. A function with no parameters
qualifies and runs once: its one argument set is empty, and a pure call repeats its result.

Discovery is its own function in `lower/` (not inside `tests()`), filling a new
`Program.contract_tests: Vec<ir::ContractTest>`:

```rust
pub struct ContractTest {
    pub name: String,      // `app.halve.contract`, `app.Meter.advance.contract`,
                           // `app.Meter.Named.label.contract` (from `impl Named for Meter`)
    pub func: FuncId,
    pub args: CodecId,     // tuple codec of the parameters, receiver first
    pub loc: Loc,          // the function's name
}
```

In unit order, then source order. A parameter whose codec is not built (none should remain) makes
the test fail as not built, as `t.forall` does.

### Running them (crate `agl-interp`, `forall.rs`; crate `agl`, the runner)

`run_tests_in` runs `prog.tests`, then `prog.contract_tests`, under the same `--filter`; each
yields a `TestResult` printed like any test, and the `N tests:` count includes them. A contract
test runs pure: no `Test`, no world; its generator stream is seeded exactly as a test's
(TS-21), so `--seed`/`--explore` replay it.

- **Draws.** Up to 1 000 argument sets from the tuple codec. Draw `d` (0-based) is an edge draw
  exactly when TS-21 makes run `d` one (0 and 1; 2 too when a `Float` leaf is free), so a
  discarded edge is never redrawn; every other draw is random at size `min(d, 99)`, as
  `t.forall`'s run `k` has size `k` (sizing by sets accepted would starve a `requires` that
  rejects every size-0 value). Each set: bind the
  parameters, evaluate the `requires` clauses in order (a false one discards the set, no trap; a
  trap while evaluating one is a failure). An accepted set calls the function through the normal
  call path, so `old`, `ensures` and nested contracts run as at any call.
- **Pass:** 100 sets accepted and none failed. **E0830:** the 1 000 draws end with fewer than
  100 accepted (over 90% discarded); no further sets run.
- **Failure:** the call ended in any trap: a false `ensures` (a `Contract` trap), an overflow on
  an edge draw, a callee's `requires`. A trap while evaluating the function's own `requires` is
  a failure too, not a discard. Shrink as `t.forall` does (TS-21), over the argument
  tuple; a candidate that fails `requires` counts as passing. Report as forall does: the seed
  line, the minimal run's trap, then at the function's `loc`:
  `contract test: failed for <args> after <n> shrinks`, where `<args>` is the debug form of the
  one argument, or `(a, b, …)` for several (the receiver first).
- **E0830 report**, one failure at the function's `loc`, a new `FailureKind::Generation`
  (`"generation"`): `E0830: <k> of 1000 generated argument sets failed `requires`: use a
  refinement type that holds what `requires` checks`, naming the first clause that discarded
  most often. The seed line prints with it.

E0830 is registered in `agl-syntax/src/codes.rs` (`inputs-cannot-generate`, summary from DOC-SPEC
14: "inputs cannot be generated"), so `agl explain E0830` works; it is reported at run time only
(TS-5 stands).

### New generators (`forall.rs`; one `Codec` variant)

| Codec | Value | Shrink |
| --- | --- | --- |
| `Set{item, ord}` | Length as `List` (a `len` refinement counts items); items at `s / 2`, drawn until that many distinct ones are in (at most `4n + 16` draws; after a repeat, no edge and the item size grows by one), sorted by `ord` with the interpreter's own ordering, built through `Ordered::from_sorted` | As `List`, on the sorted items |
| `Map{key, value, ord}` | Keys as `Set`, a value per key at `s / 2` | Drop entries as `List`, then shrink each value |
| `Value` (`json.Value`) | Kind `int(0, 5)`: null, bool, number (finite `Float`, as `Float`'s draw), string (as `Str`), array, object (`Map<String, Value>`); at depth ≥ 8 only the first four; children at `s / 2` | To `null`, then children as `List`/`Map` |
| `Union(Vec<CodecId>)` (new) | Member `int(0, m−1)`, then its value | Earlier member not tried; the value shrinks |
| `Refine{Matching}` | A target length `t`: `len`'s generator draw (`int(0, min(s, 20))` clipped to the pushed-down `low..=high`, from the chain's `Len` and `Matching` bounds alike). A random walk over the first pattern's compiled program: while the string is shorter than `t`, at a `Split` it avoids a branch that reaches `Match` without consuming another scalar when the other branch consumes one, else takes a branch by `int(0, 1)`; once at or past `t`, it takes the branch with the shorter distance to `Match` (a table computed from the program); `Any` and classes draw a member (ASCII first, as `Str`). The result is checked against every pattern and the length range; up to 100 walks, then a generation failure (below) | `Str`'s candidates, each checked |

A refinement no walk or bound can meet fails its test as `FailureKind::Generation`:
`t.forall: no value of `<T>` found` (no code: E0830 is about `requires` discards). The not-built
text no longer cites #427; no codec should still reach it.

The walk is a new `pub` method on `agl_ir::pattern::Pattern` taking a draw callback, since its
program is private to `agl-ir`.

`codec.rs` builds `Codec::Union` for `Ty::Union` where it now builds `Unsupported`; the JSON
paths never see it (`Json` excludes error unions, E0253) and treat it as an internal error.

## Errors and recovery

No compile-time diagnostic. E0830 is a test result, never a panic. Generation is bounded
(TS-21's caps; 1 000 draws; 100 walks); a pattern walk is capped at 4 096 steps.

## Spec gaps

- **TG-1** which functions get a contract test: shipped files, private included, non-generic
  (no generic `impl` either), every parameter `Data` (handles skipped), methods when the
  receiver is `Data`; test-file helpers do not; zero parameters run once.
- **TG-2** "over 90% discarded": at most 1 000 draws for 100 accepted; fewer than 100 is E0830,
  with a second line `most often false: requires …`. Edges and sizes come from the draw index,
  not from the accepted count.
- **TG-3** the runner "checks `ensures`" by calling the function: any trap fails the test (an
  overflow on an edge, a callee's `requires`, the function's own `requires` trapping). Treating
  a trap as a discard would hide the bug the edge found.
- **TG-4** name `<module>.<fn>.contract` / `<module>.<Type>.<method>.contract`; run after the
  source tests; the failure line, the argument form and E0830's text above.
- **TG-5** the five generators' distributions and shrink orders, as tabled; an unmet refinement
  is a generation failure with no code.
- **TG-6** supersedes TS-23: every `Data` type is generated. Interface laws are not run at all
  until #438 (TS-23's "fail as not built" for laws was never wired); `agl test` shows nothing
  for them.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `test/0064-contract-tests` | accepts | `halve` (`requires n % 2 == 0`) and `n % 8 == 0` (87.5% discarded) pass; a method on a `Data` record; a `mut` parameter with `old` within a refined range; a private fn; a zero-parameter fn (once); skipped (no line): a fn taking `Io`, a handle parameter, a generic fn, a method of a generic `impl`, a fn taking a closure, a fn with only `requires`, a test-file helper with `ensures` |
| `test/0065-forall-more-types` | accepts | `t.forall` over `Map<String, Int>`, `Set<Int>` (sorted, unique), `json.Value`, `Result<Int, A \| B>`, a `matching` refinement, and a `matching` type under a `len 30..=40` refinement; each property holds |
| `test/1045-contract-fails` | rejects | a false `ensures` shrinks to its minimal arguments (one argument printed bare, two as a tuple) with the seed line; an overflow trap on an edge draw; a trap inside `requires` is a failure; shrink candidates respect `requires` |
| `test/1046-contract-e0830` | rejects | `requires n == 7` over `Int` is E0830 at the function; a passing neighbour still runs |
| `test/1047-forall-more-shrinks` | rejects | a `Map` and a `Set` property shrink to one entry; a `json.Value` property shrinks; a `matching` property shrinks; a union value fails |
| `test/1048-contract-seed-replay` | rejects | a failing contract test under `--seed 5` prints seed 5 and the same minimal arguments |
| `test/1003-not-built-yet` | rejects (updated) | the `Map` forall test removed; the HTTP one stays |

**Existing cases that gain contract tests.** These accepting cases have shipped `ensures`
functions over `Data` and would gain FAIL lines: `test/0015-limits-and-contracts` (`bump`,
`Meter.advance` overflow on edges; `first_positive` false `ensures`), `test/0037-old-operand-dispatch`
(`double`, `triple`), `test/0039-old-names-an-item` (`bump`), `test/0059-lambda-frames`
(`upto`, `top`). Each stays accepting: the builder narrows the parameter's type or adds a
`requires` so the clause holds, without touching what the case pins (traps at call sites stay
as they are). Rejecting cases with such functions (`test/1002-faults`,
`test/1011-old-operand-contract`) keep their new lines only where they pass or show the
case's own point; otherwise the same narrowing.

## Review

- spec-reviewer (round 2, 9e431118): fix-then-ship — 1 MAJOR (unbuilt-codec parameter skipped silently) fixed in 56c7c36e.
- rust-reviewer (round 2, 9e431118): ship.
- spec-reviewer (review, 13e45b76): fix-then-ship — 5 MAJOR (zero-parameter discard, weak shrink pin, unpinned TG rows, name collision, stop-line order) and 3 MINOR fixed in c7776335.
- rust-reviewer (review, 13e45b76): fix-then-ship — 3 MAJOR (Set/Map `len` unfillable, unbuilt codec param, untested branches) and 3 MINOR fixed in c7776335.
- spec-reviewer (design, note draft): fix-then-ship — 4 MAJOR (edge redraw lock-up, `len` under `matching`, unrecorded trap reading, case gaps) and 3 MINOR fixed in the note before cases.
