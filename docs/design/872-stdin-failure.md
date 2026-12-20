# 872: `testing.stdin_failure` scripts a failed console line read

**Implements:** DOC-SPEC 13 `std.testing` (rev 858), `Console.read_line` (ruling #867).
**Pitfalls:** none specific. **Status:** built

## Scope
Ruling #872: `pub fn stdin_failure(io: Io, reason: String)`, "the console line read after the
lines queued so far gives Err(Failed(reason))". Under `agl test` the simulated console can now
reach the error branch of `Console.read_line`, which until now only the real `Io` could
(design 867, AR-49). Nothing changes under the real `Io`.

`agl build` has no `std.testing` path: `agl-llvm` emits no `testing` native, and test files are
run only by `agl test`, which interprets. A built program's simulated console is always
`Ok(None)` (design 867). E0820 rejects every `testing` call outside a `_test.agl` file, so a
built program can never reach one. The change is interpreter and checker only.

## Design
- `crates/agl-check/std/testing.agli`: the signature, after `stdin`. `std_lib.rs`: `stdin_failure`
  in the `testing` module's values. It is a `testing` function, so the existing E0820
  (`test-simulation-forbidden`) applies to it outside test files with no new code.
- `crates/agl-interp/src/world.rs`: the simulated standard input stays one queue, in call
  order, but of `enum Scripted { Line(String), Failure(String) }` instead of `String`, in both
  `World` and `Side`. The swaps (`trade_observed`, the side worlds) move the queue whole, as now.
- `natives/sys.rs`: `testing.stdin` pushes `Line`s; `testing.stdin_failure` pushes one
  `Failure(reason)`. `Console.read_line` under simulation pops the front: `Line(l)` →
  `Ok(Some(l))`, `Failure(r)` → `Err(Failed(r))`, built by the same `read_line_failed` the real
  path uses (so the value and its trace match a host failure), empty → `Ok(None)`.
- The cancellation check (`io_point`) stays before the pop: a cancelled read consumes
  nothing, a queued failure included (AR-19).

## Errors and recovery
No new diagnostic. Wrong argument types get the checker's existing call-argument mismatch;
use outside a test file gets E0820. The interpreter never panics on any queue state.

## Spec gaps
- **Interleaving.** "After the lines queued so far" read as: one queue in call order.
  `stdin(["a"])`, `stdin_failure("x")`, `stdin(["b"])` reads `a`, `Err(Failed("x"))`, `b`,
  then `None`. Lines queued after the failure come after it. Several failures each fail one
  read, in order. Decision AR-75.
- **After the failure.** The failure is consumed by the read that reports it; the next read
  gives the next queued line, or `None` when none is left. This matches AR-49 under the real
  `Io`: a bad line is consumed and a failed host read leaves no state, so the next call reads
  on. The failure consumes no line of its own: `Failed` stands for the read, not for a line
  taken from the queue. A failure queued after a read gave `None` is still read next: under
  simulation the queue has no sticky end (SM-14), unlike the real `Io` (AR-49). Decision AR-75,
  which also amends AR-49's last sentence (the simulated `Err` branch is now reachable) and
  extends SM-14 (a read past the lines may give a queued failure); `docs/decisions.md` is
  add-only, so the amendments live in AR-75, not in edits to those rows.
- **The reason** is passed through verbatim, the empty string included; it is not checked
  against AR-49's two fixed texts, so a test can mimic either or neither. Decision AR-76.

## Conformance plan
| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `test/0085-console-read-line-stream-error` (extended) | accepts | a queued failure reaches `count`'s `?` and the error branch: `Err(Failed(reason))` |
| `test/0086-stdin-failure-interleaved` | accepts | lines before and after, two failures in a row, `None` after the last, a failure queued after the end, empty reason (AR-75, AR-76) |
| `test/0087-stdin-failure-cancelled-read` | accepts | a read cancelled before it runs leaves the failure queued (AR-19) |
| `test/1073-stdin-failure-question` | rejects | the failure through `?` fails the test: `returned Err(Failed("x"))` with the read's return trace |
| `check/0016-std-testing` (one line added) | accepts | `testing.stdin_failure(io, "x")` in a test file checks clean |
| `check/1652-stdin-failure-argument-types` | rejects | an `Int` reason and a missing reason: existing call errors, one each |
| `check/1653-stdin-failure-outside-tests` | rejects | E0820 in `main.agl` |

Cases compare with `t.equal(…, want: Err(stream.Failed("x")))`, as `test/0054-sim-fs-edges`
does for `fs.Failed`. 0087 pins AR-19 for the new entry, not a new decision.

Docs: `docs/language/tests.md` (the `testing` table), `crates/agl/src/guide.md` (the `testing`
list), through `agl-docs`.

## Seen, not filed

## Review
- spec-reviewer (design, 0b44bedc): fix-then-ship — 3 MAJOR (case numbering, no failing-side case, AR-49/SM-14 amendment) and 1 MINOR (AR-75 text) fixed in the next commit
- spec-reviewer (review, 88f4a191): ship — 1 MINOR (failure queued after a partial read) fixed in the next commit
- rust-reviewer (review, 88f4a191): ship — 3 MINOR (AR-19 cite, duplicated success arms, surplus derives) fixed in the next commit
