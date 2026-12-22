# 935: No poisoned `Locked`, and `Trap.raise`

**Implements:** DOC-SPEC 9 ("Traps" rule 2, "Raising a trap again"), 11 ("Shared state", "A trap
inside `with`"), 15 (`Locked` and `Trap.trace` rows), rev 858. **Pitfalls:** IMP-20, IMP-21 (its
"poison any `Locked` cell" is older than rev 858; DOC-SPEC 11 wins). **Status:** built

## Scope
`task.Poisoned` goes; `with` and `read` fail only with `Cancelled`; a trap in `with` leaves the
value as the body left it; `trap.raise()` continues a trap, in `agl run`, `agl test` and compiled
programs. Not here: what the serve functions answer when a handler traps (open in DOC-SPEC 16),
`@notrap`.

## Design

**Checker.** `std/task.agli` drops `Poisoned` (also `std_lib.rs`, `std_sigs.rs` `std_error`).
`std/prelude.agli` gains `impl Trap` with `fn raise(self) -> Never`; `Trap` joins
`PRELUDE_OWNERS`. Its fields, its constructor, its patterns and a package's impls on it keep
working. A std call of type `Never` ends its block as any `Never` call does: as a tail, a `match`
arm and a `guard … else`. A call of type `Never` no longer fixes an open expected type
(`infer.rs`), so an `Err(trap) => trap.raise()` arm may come before `Ok(v) => v` (EL-3a).

**Value kept, interpreter.** `with_cell` calls with `keep` set (`call_value_kept`) and writes the
final value back after every stop, the call limit's included.

**Value kept, compiled.** `with`'s pad stores `out` back (`agl_rt_with_put`) where it called
`agl_rt_poison` and released it, then releases the frame and resumes. The poison flag hid four
states that a later `read` can now see; each must hold:

1. *The call limit.* `with` takes the value and then opens the callee's frame, whose raise at the
   limit is outside the pad. The value must be back in the cell on that path too.
2. *A trapping package `cmp`.* After a trap the runtime's `order` answers "equal", so
   `tree_insert` replaces another entry's value and `tree_remove` removes another entry before the
   caller raises. Both must search before they change anything and leave the tree as it was when a
   trap is pending; `insert` still releases the entry it was given. Same content as the
   interpreter, which searches first.
3. *Marks (GT-7).* `f(mut x.b.items)` marks the place after the call returns, when its last box is
   marked. A trap skips that, and `put_value`'s walk stops at the marked box, so unmarked storage
   would sit in a cell other tasks read. A call with a written place under a box therefore marks
   on its unwind edge too, before the frame's releases: direct calls (`emit.rs`) and calls of
   function values (`closure.rs`). `call_eh` shares pads by the places they release; a pad that
   marks is not shared with one that does not, nor between different places. A callee of type `Never`
   marks there too: `mark_places` skips it, as nothing follows the call. `Map` and `Set`
   members raise a pending trap before the mark, but by (2) the tree is unchanged; `tree_insert`
   must not have made the header unique by then. `fill` cannot run in a body that makes nothing
   but plain data: a cell holds no resource, and the walk for a `Bytes` place outside a cell is
   not read by another task after a trap.
4. *Moves.* `Expr::Move` is emitted only for a resource given away (`facts.moves`), and a cell
   holds none, so a `mut` parameter of a `with` body is always whole.

**A `Never` body.** `agl build` refused `cell.with(io, fn(mut xs) { trap.raise() })`; it compiles
now, as `isolate`'s does, with no value to store on return.

**`raise`, interpreter.** `Stop::Trap(kind, message)` stays, so each place that matches a trap
still does. `Failure` gains the raised trap's `location` and `trace` as text. `f.loc` stays the
`raise` call, for the constant evaluator's diagnostic. Every reader of a trap's place takes the
text when it is there: `isolate`, `stopped` (with its callers for tests, which pass only the stop
and the place today) and `main_stopped`, `call_handler`.

**`raise`, compiled.** `agl_rt_trap_again(kind, message, location, trace)` borrows its arguments
and copies their bytes into the task's trap data, which gets a second form holding text in place
of site indices, in the same single block, so `drop_report` and `move_report` do not change.
`agl_rt_caught` and `agl_rt_handler_trapped` read either form. The report is
`<location>: trap <Kind>: <message>`, then one line for each entry of `trace`. For a caught trap
that is byte for byte the report it would have had. The emitted code then raises as any trap does.
The receiver is held while it raises, so a pad releases a temporary one.

## Errors and recovery
No new code. `task.Poisoned` is an unknown name in a type (`name-unknown` or what any unlisted
`task` member gives), once per use, with no second diagnostic from the `Result` that holds it.
`trap.raise(1)` and `trap.raise` as a value get what any std method gets.

## Spec gaps
| ID | Question | Choice |
| --- | --- | --- |
| TR-11 | May a `Trap` built by hand be raised (#932) | Any `Trap`, as the signature says, until ruled |
| TR-12 | What a report shows for a raised trap whose `location` is no `path:line:col`, or whose `trace` is empty | The text as it is; no trace lines for an empty `trace`. `agl test --json` gives a span only when `location` reads as `path:line:col` |
| TR-13 | Whether `raise` adds a kind to the API `traps` line | No: DOC-SPEC 14 lists `assert`, `todo` and contracts not proved. DOC-SPEC 2 says the line is there "when the function can trap", which the two do not settle for `raise` |
| TR-14 | A constant whose evaluation raises a trap | Charged at the `raise` call, which is a place in the package |
| TK-28 | What `Locked` holds after a trap at each place a body can stop | The value at the last completed change: an `insert` or `remove` whose key's `cmp` trapped changed nothing; a call that never started changed nothing. Supersedes the poisoning in NS-5 and the `task.Poisoned` in STB-2 and SM-6 |

## Conformance plan
| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `agl-run/0193-build-locked-after-trap` | accepts | value kept after a partial change, build-then-assign, a nested `mut` call under boxed fields, a false `ensures`; later `with` and `read` work |
| `agl-run/0194-build-locked-cmp-trap` | accepts | a `Map` and a `Set` in a cell unchanged after a trapping `cmp` |
| `agl-run/0195-build-locked-call-limit` | accepts | the cell readable after a `StackOverflow` at `with` itself |
| `agl-run/0196-build-trap-raise` | accepts | a trap caught, raised and caught again is equal, through a task and a repair |
| `agl-run/0197-real-net-serve-raise` | accepts | a compiled serve handler logs a raised trap's own place |
| `agl-run/1132-build-trap-raise-main` | traps | the report and 101 of the first trap |
| `agl-run/1133-build-trap-raise-by-hand` | traps | TR-11, TR-12 |
| `test/0093-trap-raise` | accepts | forms of `Never`, fields and `raise` side by side |
| `test/1070-trap-raise-fails` | fails | the test report names where the trap began |
| `test/0035-sim-serve` | accepts | a handler that raises again logs the first place; the shared cell stays usable |
| `agl-run/0198-build-trap-raise-boundaries` | accepts | `raise` through `each`, `within`, `shielded`, and a body beside a trapped task |
| `test/0095-never-call-decides-no-type` | accepts | EL-3a |
| `check/1547-task-poisoned-gone`, `check/1550-task-poisoned-pattern` | rejects | the name in a type; in a pattern (an unknown std name is reported once a file) |
| `test/0094-stand-in-trap-keeps-place` | accepts | a stand-in that traps leaves its `mut` place whole |
| `check/1548-trap-raise-misused` | rejects | an argument; `raise` as a value |
| `check/1549-trap-raise-in-a-constant` | rejects | TR-14 |
| `api/0039-trap-raise` | accepts | TR-13 |

The marks of (3) are pinned by a unit test on the emitted IR, beside the one for returning calls (a direct call, a function value's, and a `Never` callee),
and the tree of (2) by a unit test in `agl-rt`. Cases that name `Poisoned` lose it; `1068` becomes
`1068-build-locked-trap-in-task`.

## Seen, not filed
- `docs/toolchain/build.md` listed `Locked.with` of a function-typed parameter as not compiled; it is, and the line is gone.
- `agl build` refuses a call of type `Never` as an operand, `n + stop()`; `agl run` accepts it. The same before this slice.
- DOC-SPEC 7 "Never" gives a closure whose body has type `Never`, and whose result nothing else decides, the
  result `()`. Where that type comes from a call the checker keeps `Never`, as before this slice:
  `match io.isolate(fn(i) { trap.raise() }) { Ok(_) => 0, Err(_) => 1 }` is `match-arm-unreachable`.

## Review
- spec-reviewer (design, 284a8148): fix-then-ship. 7 MAJOR, 2 MINOR, all fixed in the note and the cases.
- spec-reviewer (review, 4ac6d9cd): ship. A call of type `Never` fixed an open type, so an `Err` arm that raises could not come first: fixed here (EL-3a). 3 MINOR fixed; the `traps` line is #942.
- rust-reviewer (review, 4ac6d9cd): ship. 1 MINOR fixed (`test/0093`, `raise_keeps_every_kind`).
- spec-reviewer (round two, 7916a713): the EL-3a change is sound; two cases lacked expected files, now blessed. The gate then showed that it changed closures whose whole body is `Never` (`agl-run/1080`, `check/1610`); it is narrowed to leave them as they were.
