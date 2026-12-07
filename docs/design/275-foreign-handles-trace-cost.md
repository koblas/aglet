# 275: `testing.handle`, eager foreign release, and a trace-cost test

**Implements:** DOC-SPEC (rev 493) 6 ("Type arguments"), 8 ("Foreign functions", rule 5 and the
type table), 10 ("Resources", rules 3, 5, 6), 13 (`std.testing`: `handle`). **Pitfalls:** IMP-21
(abandon order). **Issues:** #310 (SI-R1, ruling #309), #275 (the trace-cost test; decision
TR-10, since TR-9 is taken), ruling #349 (SH-R1). **Status:** built. Rulings #349 (rev 498) and #368 (rev 502) changed SH-2, SH-6, SH-9 and added SH-10; `docs/decisions.md` holds the current readings

## Scope

| In | Left |
| --- | --- |
| `testing.handle<R>(io) -> R` (#310) | A checker rule for a non-foreign `R` (SH-1 makes it a test failure) |
| A foreign resource type's abandon action under simulation, eager at scope end (#310) | Foreign resources in integration tests (SI-5: compiled, Phase 2) |
| A foreign call that takes a foreign resource gives it to C (SH-4) | E0900/E0901 (another slice, in `agl-check/types`) |
| The trace-cost integration test (#275); kept here because the wave assigned it with #310 | The `allocs`/`bytes` figures (step 8) |

## Design

**IR** (`agl-ir`). `Shape::Foreign { symbol: String }` for a `foreign resource type`;
`Func::symbol: Option<String>` for a `foreign fn`. The std call of `testing.handle` carries the
`TypeId` of its monomorphized `R` when `R` is a foreign resource type of the program, else the
written name of `R` for SH-1's message (a field on `StdRef`, like `codec` and `stream`).
Lowering (`agl-check/src/lower/`) fills these; `types/std_sigs.rs` gains
`handle<R>(io: Io) -> R` and `std_lib.rs` the member. The type-argument rule (E0422) exempts
`testing.handle`'s `R` itself, as it does `Option`/`Result` (SH-7); a resource nested in `R`
(`List<Stream>`) is still E0422, and `R` second-class is still E0440. No other `agl-check` change.

**Values** (`agl-interp`). A foreign resource value is a `Value::Res(Arc<ResId>)` over a new
slot kind `Res::Foreign { ty: TypeId }` in the world of `handle`'s `io`. `World` keeps
`live_foreign: usize`, the count of foreign slots neither released nor given away.

**Abandon action** (SH-2). The C function of type `R` is the symbol in its declaration. Its
stand-in is the one registered for a `foreign fn` of the program whose symbol is that symbol
and whose only parameter has type `R`, lent or `take`; its result, of any type, is discarded.
With several such bindings in the type's package, the first declared, whether or not it has a
stand-in (ruling #349). The
abandon action calls that stand-in with a value naming the released slot, which is no longer
live, so the stand-in's own release of it does nothing. Stand-ins are looked up in the test's
world (SI-3), whatever world the handle's slot is in (SH-8). With none registered the test
fails with the `no-stand-in` stop (SI-1): "no stand-in for `free_stream`, the abandon action of
`app.Stream`: bind it with a `foreign fn` and register one with `testing.stand_in`".

**Eager walk and its order** (SH-3). Only the eager walk frees a foreign slot; `World::sweep`
skips them, so the lazy walk never runs program code. While `live_foreign > 0`:
- At the end of a scope, `release`/`release_lets` clear bindings **newest first** (reverse
  binding order). For each binding, before clearing it, collect the foreign handles its value
  holds in field order (records, sums, tuples, `Option`, `Result`, user resource records), then
  clear it, then abandon each collected handle whose strong count is now zero, **last field
  first** (DOC-SPEC 10: a resource type abandons its fields in reverse order).
- After each statement, and after each frame pop on every path (normal end, `return`, `break`,
  `?`, a trap, a kill, cancellation), any other foreign slot with no strong count left (a
  temporary, a frame's parameters) is abandoned, newest slot first.
With no foreign value live, each point costs one integer compare.

**Failures in an abandon action** (SH-5). The stand-in is pure (no capability), so it can only
return, trap or run out of steps. On a normal path a trap in it is a trap at the end of the
scope. On a path already failing (a trap, a kill, `no-stand-in`), the first failure stands and
the abandon action's own is dropped; the remaining abandon actions still run.

**A stand-in is C** (SH-4). Before a foreign call runs its stand-in, each argument of a `take`
parameter whose type is a foreign resource type is marked given away (`live_foreign` down, no
abandon action): C owns it, so the stand-in dropping it runs nothing. After the stand-in
returns, each foreign handle in the result whose slot is given away is live again, since
compiled code would own the returned pointer. A lent argument stays live throughout.

**TR-10** (`crates/agl-interp/tests/trace_cost.rs`, its own binary). `agl_interp` exposes
`#[doc(hidden)] pub fn trace_probe() -> (usize, usize)`: `trace::COST` and `trace::live_bytes()`.
The test runs a program that holds `N` traced errors, then the same with `N` plain values, and
checks that the difference of the raw allocator deltas (`heap_now() + live_bytes()`) is
`N × COST` within the size of the values' own trace slot, and that `live_bytes()` is back at
its start after each run.

## Errors and recovery

No diagnostic. Two new test failures, stops that fail the test (not traps): `testing.handle`
with a non-foreign `R` (SH-1), and the missing destructor stand-in (SH-2).

## Spec gaps

| Id | Question | Reading |
| --- | --- | --- |
| SH-1 | `testing.handle<R>` with `R` not a foreign resource type (`Int`, `fs.File`, a package `resource type`) | The test fails: "`testing.handle`: `fs.File` is not a foreign resource type", as SI-2 does. A checker rule would be earlier; candidate for DOC-SPEC 16 |
| SH-2 | Which stand-in is "the stand-in for its C function" | A `foreign fn` bound to the symbol with one parameter of type `R`; result discarded; lowest `FuncId`; none → `no-stand-in`. Ruling #349 (3) |
| SH-3 | "At once when the value reaches the end of its scope" | At the release of its binding, newest binding first and last field first; temporaries at the end of their statement; every exit path |
| SH-4 | A foreign call that takes one | The stand-in is C: a taken argument gets no abandon action; one it returns is live again |
| SH-5 | A trap in an abandon action while already failing | The first failure stands; later abandon actions still run |
| SH-6 | Observing the release | Ruled #349 (4), rev 498: the destructor's stand-in may take a leading `Io` and log |
| SH-10 | A destructor stand-in with an `Io` that waits | Ruled #368 (b), rev 502: its `Io` is in the releasing scope, so a wait in a cancelled scope is `Err(Cancelled)` at once |
| SH-7 | `handle<R>` returns a resource `R` bare (E0422 conflict) | Exempt, as `Option`/`Result`; nested resources still E0422. Ruling #349 (2) |
| SH-8 | A handle from a second world (`t.simulated`) | Its slot is in that world; its destructor stand-in is the test's world's (SI-3) |
| SH-9 | A stand-in for a binding with no `Io` | Ruled #349 (b), rev 498: the stand-in may take a leading `Io`; `testing.stand_in` passes the test's. The checker records the form |

## Conformance plan

Handles have no identity, so every order case uses two foreign types whose destructor stand-ins
trap differently (`todo` against an overflow), caught by `isolate`.

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `test/0037-foreign-handles` | accepts | a stand-in with `Io` returns a handle in `Option`; a test-made handle passed to code; a lent handle reaches another stand-in; release at scope end runs the destructor (trap caught by `isolate` before the next statement); newest binding first; last field first in a record; in a tuple and an `Option`; exits by `return`, `break`, `?`, a trap and cancellation; `free(take s)` runs the stand-in once; a stand-in returning its taken handle (SH-4) releases it later; a destructor binding with a result; in a spawned task; a second world (SH-8) |
| `test/1011-foreign-handle-failures` | rejects | `testing.handle` at `Int`, `fs.File` and a package `resource type` (SH-1); no destructor stand-in (SH-2); a trap in the destructor at a normal scope end fails the test there; a second trap during unwinding leaves the first (SH-5) |
| `check/0044-testing-handle` | accepts | `testing.handle(io)` inferred and `testing.handle<Stream>(io)` written; not E0422 (SH-7) |
| `check/1130-testing-handle-arguments` | rejects | `handle<Io>` E0440; an uninferred `R` E0210; `handle<List<Stream>>` E0422; `testing.handle` in a non-test file E0820 |
| `crates/agl-interp/tests/trace_cost.rs` | — | TR-10 |

## Review

- spec-reviewer (design, uncommitted): fix-then-ship — 6 MAJOR fixed in this revision (ruling #349 opened for SH-2/6/7/9), MINOR TR id fixed, MINOR scope kept (wave assignment)
- rust-reviewer (review, 33070bd6): fix-then-ship — 2 MAJOR, 3 MINOR all fixed in 73010904
- spec-reviewer (review, 33070bd6): fix-then-ship — 5 MAJOR fixed in 73010904 (ruling #368 opened and built), 1 deferred (#369, the bare-call E0210 gap), 2 MINOR fixed
- spec-reviewer (round 2, 73010904): fix-then-ship (records) — SH-6, SH-9, TK-10 rows updated (SH-12); the `Sender` case deferred (#372)
- rust-reviewer (round 2, 73010904): ship
