# 054: return traces in `agl test`, and `--explore` / `--seed`

**Implements:** DOC-SPEC 9 ("Return traces"), 11 ("Scheduling", rule 6 of "Select"), 12, 14
(`agl test` flags). **Pitfalls:** IMP-16 (one draw per decision; unchanged here). **Invariants:**
INV-10 (tests deterministic by default). **Decisions touched:** IN-5, IN-12, SM-4, SM-11, TL-4,
TK-2. **Issues:** #104 (IN-12), #208 (TK-2). **Status:** built

## Scope

In: every `Err` carries a return trace in the interpreter, and `agl test` prints it when a test
returns `Err` (text and `--json`); `agl test --seed n` seeds a test's simulated world;
`agl test --explore n` reruns each test under `n` further seeds and names the seed that failed.

Out, left open with a comment (the batch is too big for one reviewable PR, and three of them edit
`agl-check/src/lower/`, where DF-5, DF-6 and DF-7 are working now):
- #211 (spawner thread, shared natives, `Wait::Io`, spinning task) and #205 (shared stream call,
  `cause_body` arms): no-behaviour refactors, later Direct-lane PRs.
- #201 (stream makers as function values) and #168 (the JSON codec of `Trap`): lowering work in
  `agl-check`, after the DF batches merge.
- `agl run` printing the trace when `main` returns `Err`: `agl run` is not built (step 9).
- Generators (`t.forall`, #102): when built they draw from the same per-test seed.

## Design

**The trace (agl-interp, `value.rs`).** `Data` gains `trace: Option<Box<Trace>>`, set only on a
`Result`'s `Err`. `Trace { sites: Vec<Site>, dropped: u32 }` keeps the first 16 sites and counts
the rest; `Site { loc: Loc, what: SiteKind }`, `SiteKind = Err | Try | Std(op)`. It sits outside
`fields`, so `equal`, `compare`, `debug`, `Show`, hashing and the codecs (which read `ty`,
`variant` and `fields` only) ignore it with no change: §9's "a program cannot observe a trace".
A boxed field keeps every other `Data` one pointer bigger only. The interpreter's `Vec` is a host
allocation counted by the heap limit (TL-3); a trace is at most 16 sites, so no case can move.

**Where a trace starts, grows and continues.**

| Spec rule | IR | Interpreter |
| --- | --- | --- |
| `Err(...)` starts one at its position | new `Expr::ErrAt { value, from: Option<Slot>, loc }`, emitted by lowering only around a `Construct` of the prelude `Result`'s variant 1 | builds the value, then starts the trace at `loc` (or continues, next row) |
| inside a match arm whose pattern is `Err(...)`, `Err(...)` continues the matched value's trace and appends its own position | new `Pat::Traced { slot, pat }`: lowering wraps a top-level `Err(..)` arm pattern in a fresh slot, and every `ErrAt` lowered in that arm's body (not inside a lambda in it) gets `from: Some(slot)` | when the pattern matches, the slot gets a carrier: an `Err` `Data` with no fields and the scrutinee's trace, so no resource is held by it (TK-10 unchanged). `ErrAt` copies the carrier's trace, then appends |
| `expr?` that returns appends the position of the `?` | `Expr::Try(Box<Expr>)` becomes `Try { value, loc }`, `loc` the `?` token | on `Leave` of an `Err`, appends `Try` at `loc` |
| `ok_or` and every runtime operation start one at the call | none | one choke point after a native returns (in `std_call` and in `call_value`'s `Callable::Std`): a top-level `Err` with no trace gets one at the call's `loc`, `Std(op)` |
| `map_err` continues and appends at its call | none | the same choke point: for `map_err`, the new `Err` takes the receiver's trace, then appends |
| `Err` used as a function value | none | `call_value`'s `Callable::Ctor` for variant 1 of `Result` starts one at the call |
| the trace travels through bindings, results, messages and `join` | none | it is part of the value |

An `Err` a native passes through unchanged (`or`, `and_then`, `map` on an `Err`, `join`, `recv`)
keeps its trace, because the choke point only fills a missing one.

**The report (agl-interp, `lib.rs`).** A `returned-err` failure gets lines under its message:

```
FAIL  pkg.spec.a.loads
      returned Err(NotFound("x"))
        return trace:
          src/store.agl:12:5    Err(…)
          src/store.agl:20:18   ?
          spec/a.spec.agl:4:20  ?
```

origin first, the position column padded to the widest plus two, then the site's label: `Err(…)`,
`?`, or the std member's name (`ok_or`, `map_err`, `read_text`). When sites were dropped, a last
line `… and N more`. `--json`: every failure object gains `"return_trace"`, an array of the
existing span shape (empty unless `returned-err`), and `"return_trace_dropped"`, a count.

**Seeds (agl-interp `eval.rs`, agl `main.rs`).** `run_test` takes a seed and builds
`World::new(seed)`, which seeds both the scheduler's stream and `Rand`'s (they stay separate
streams, as TK-2 and SM-4 say). A new `Options { filter, limits, integration, seed, explore }`
replaces `run_tests_in`'s arguments. Each test runs at `seed` (default 0), then, under
`--explore n`, at `seed + 1, …, seed + n` (wrapping), stopping at its first failing run, whose
failures are reported. `TestResult` gains `seed: u64`, the seed of the run reported (the failing
one, else the base). Text: a failing result whose seed is not 0 prints `seed N: replay with
agl test --seed N` as its first detail line, so default output stays byte-identical. JSON: every
test object gains `"seed"`. `--all` and `--copies` still exit 2.

## Errors and recovery

No diagnostics. A trace never fails a test and never stops one; an internal inconsistency (a
carrier slot holding something else) starts a fresh trace instead of failing.

## Spec gaps

Recorded in `docs/decisions.md`, "Return traces and `--explore`": TR-1 (labels and file paths),
TR-2 (every returned `Err` prints), TR-3 (lexical `Err` arms; lambdas start fresh), TR-4 (what
"any runtime operation" covers: std members, `select`, the `lines`/`chunks` task; a `?` on an
untraced `Err` starts one), TR-5 (dropped count), TR-6 (`Trap.trace` is the call stack at the trap, ruled in #259), TR-7
(a guard's `else` continues, ruled in #258), TR-8 (trace storage is counted by the heap limit,
deferred #260), TR-9 (`Err` as a value), SD-1 (explore seeds, `--seed` range, `--explore 0`),
SD-2 (`--seed` before generators). Out of scope and scheduled: `agl run` printing the trace (step
9), `noalloc` legality (E0730), release builds keeping traces (Phase 2).

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `test/0045-return-traces` | accepts | traces take no part in `==`, `string.debug`, the JSON codec or `Show`; a message and a `join` carry the value |
| `test/1025-return-traces` | rejects | a three-hop chain; a direct `Err`; `ok_or`; a std error; `map_err`; an `Err` arm; a lambda in it; a guard's `else`; `join`; a channel; 16 and 17+ positions; `Err` as a value; a `select` send; `g.lines` |
| `test/0046-explore` (`--explore 3`) | accepts | tests every seed agrees on |
| `test/1026-explore` (`--explore 4`) | rejects | an interleaving, a `select` choice and a `?` failure that seed 0 passes |
| `test/0047-seed` (`--seed 1`) | accepts | a test that passes at seed 1 only |
| `test/1027-seed-replay` (`--seed 1`) | rejects | the replay of 1026's seed-1 failures, trace included |
| `test/1028-seed-and-explore` (`--seed 5 --explore 2`) | rejects | seeds 5 to 7; a base-seed failure is reported at once |
| `test/1029-seed-wrap` (`--seed 2^64-1 --explore 1`) | rejects | the further seed wraps to 0 |
| `cli.rs` | — | `--json` `seed` (base and explored), `return_trace`, `return_trace_dropped`; bad `--seed`/`--explore` values and `--all`/`--copies` exit 2; `--explore 0` |

## Review

- spec-reviewer (design, f1da212): fix-then-ship — 5 MAJOR fixed (runtime-built `Err`s, TR-8 recorded and deferred #260, guard `else` TR-7 with ruling #258, file paths in TR-1, missing cases), MINORs fixed or recorded (SD-1 range, SD-2 `t.simulated`, ruling #259)
- rust-reviewer (review, 555a8b1): ship — 1 MAJOR fixed (seed arithmetic cases 1028, 1029, `cli.rs`); MINORs fixed (`Arc<Trace>`, `map_err` op found once, `loc_of`, docs, guard slot only on `Ok` guards, comment on `Err` arms); `run_tests_with` kept, the heap baseline test calls it
- spec-reviewer (review, 555a8b1): fix-then-ship — 3 MAJOR fixed (a `Some` guard keeps the `Err` arm around it, TR-4 records and pins an untraced pass-through, `--seed`/`--explore` range cases); MINORs fixed (SD-2 wording, `cli.rs` doc and JSON pins) or deferred (#266)
- Rulings #258 and #259 (DOC-SPEC rev 471): TR-7 as built; TR-6 changed to fill `Trap.trace` with the call stack, in a follow-up commit
