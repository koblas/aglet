# 714: `agl build` releases and frees by reference counts

**Implements:** DOC-SPEC 10 (Memory, rules 1 to 3, Copies table), DOC-SPEC 15 (lowering table
rows Counts, parameter modes, `List`, `String`/`Bytes`, Sum; "What having no collector adds":
every exit releases, counts removed before LLVM). **Pitfalls:** IMP-20, IMP-27. **Decisions:**
BK-5, BK-12, BK-14, BK-15, GT-11; this slice adds BK-18 to BK-24, supersedes BK-15, and narrows BK-12 (heap limit ruled in #722, null niche deferred to #723).
**Status:** built

## Scope

Under `agl build`, every counted value is released when its owner goes, and freed when its
count reaches zero; a mutation of a value with one owner writes in place (rule 3), so the
BK-15 departure ends. Covered: `List`, `String`/`Bytes` buffers, `Map`/`Set` tree nodes and
headers, closure and `Seq` environments, boxes. Every exit of a frame releases: the end of a
block, `return`, `?`, `break`, `continue`, and a `return` inside a statement-position `if` or
`match`. An ownership pass over `agl-ir` removes counts on borrows and moves last uses. The
runtime counts live allocations and copies; the compiled conformance mode asserts zero live
allocations at every normal exit.

Left out:
- Traps end the process directly (BK-5): no release on the trap path. When unwinding arrives
  with tasks (#711) or resources (#712), its landing pads must run the same scope releases.
- The heap limit and `OutOfMemory` at `heap_mib` under build, and the null niche for `Option`
  of a pointer: both in #714's list, neither needed to free memory. The niche goes to a new
  `deferred` issue; the heap limit to a `ruling` issue, since TL-3 counts interpreter bytes and
  the spec does not say what the build's limit counts, so whether it can trap at the same point
  as `agl run` is the user's call. BK-12 keeps its "no heap limit, no `OutOfMemory`" half.
- Atomic counts (#711): no tasks, so the top bit stays clear and reserved.
- #720 (value-position arm ending in `return`): not needed, statement-position exits suffice.
- Rule 1's handle clause: no handle is compiled yet. #711 adds its case: a channel closes at the
  end of its last `Sender`'s scope, never at that binding's last use.

## Design

**Counted objects.** Every heap object starts with `i64 count`; bit 63 is reserved (crossed
tasks, #711) and bit 62 marks a **static** object that retain and release skip (string
literals). Objects: list buffer `{count, len, cap, elems}`; tree header and node (BK-14);
closure/`Seq` env `{count, drop, captures…}`; box `{count, payload}` for a recursive field;
string buffer `{count, bytes…}`.

**Strings.** `%str` stays `{ptr, off, len}` by value with `ptr` at the bytes; the buffer's count
is the word at `ptr - 8`. Literals become `{i64 STATIC, [n x i8]}` globals. Runtime string
results no longer come back as a malloc'd `Str` header (a leak per call): each runtime call
writes the result through an out pointer, or returns it by value. `slice`, `trim`, `split`
and the other views retain the buffer.

**Release and drop helpers.** `helper.rs` emits, beside `retain_T`, a `release_T(ptr to value)`
for each counted type: for a pointer it is null-safe, skips a static object, decrements, and
at zero calls `agl_rt_free_later(obj, drop_fn)`. `drop_fn` releases the object's contents
(list elements through the element's `release_T`; a node's key, value, left, right; an env's
captures through the `drop` word the closure stored when made; a box payload). Records,
tuples, sums and function values release their counted fields (a sum by its tag).
**Freeing never recurses:** `agl_rt_free_later` pushes onto a runtime worklist; the outermost
call drains it (drop then `free`) under a reentrancy flag, so a 10^6-long box chain or `Seq`
chain frees in constant stack. The worklist's own storage is runtime-internal, not counted.

**Runtime.** `alloc` and a new `free` keep `LIVE` (allocations minus frees) and `COPIES`
(buffers and tree nodes copied because shared). `agl_rt_list_unique`/`reserve` and tree
`writable` now **release the original** after copying (it is shared, so this never frees it):
the copy replaces this owner's reference. A tree insert that overwrites a value releases the
old one; a removed node is released. `main` calls an emitted `@agl_release_globals` (module
constants initialized, `args`) after the program returns, then, when `AGL_RT_STATS` names a
file, writes `live N\ncopies N\n` there. Never stdout or stderr: they must equal `agl run`'s.

**Owned and borrowed slots.** A slot **owns** its value when it was bound from a +1 value: a
`let`/`var` (a borrowed initializer is retained, BK-15), a `take` parameter, a `for` variable,
and every pattern binding (a binding of a borrowed scrutinee's part is retained at the bind,
as BK-15 already lists patterns as owning positions). A slot is **borrowed** when the caller or
an environment holds the count: a read or `mut` parameter, a lambda's read parameter, a capture
loaded from `env`. Only owned slots are registered in scopes, moved, or released early; a
borrowed slot is never released by this frame, and a value copied out of it into an owning
position is retained.

**Ownership in the emitter.** One rule: an expression yields an **owned** value (+1: a new
allocation, a retained place read, a call result) or a **borrowed** one (+0: a place read in a
borrow position). An owned value goes to exactly one owning position (BK-15's list) or is
released after its consumer. So:
- *Scopes.* The emitter keeps a scope stack: a block, a `match` arm, a loop body (each
  iteration), a function. Binding a counted slot (`let`, `var`, pattern bindings, `for`
  variables) registers it in the innermost scope. A scope's end releases its slots, newest
  first. `return` and the `Err`/`None` path of `?` release every scope of the frame (the
  returned value is owned before that), traversal counts of the loops they leave included.
  `continue` releases the scopes of the body only; `break` also releases the traversal count
  of each loop it leaves; the loop's normal end releases its own.
- *Pending temporaries.* An owned value held while a later sibling is evaluated (`f(a(), b()?)`,
  a list literal, a constructor, an owned `match` scrutinee) is on a pending stack; an exit
  emitted meanwhile releases it too. The stack is LIFO with evaluation, so each pending value
  dominates the exit.
- *Borrow positions with an owned value* (`print(f"…")`, a read argument `g(xs.filter(p))`,
  the receiver of a reading member, an operand of `==`, an expression statement such as
  `xs.pop()`) release it after the consumer.
- *Assignment* `x = e`, a field store and `xs[i] = v` evaluate the new value, release the old,
  then store. A `mut` argument passes the caller's slot address with no count (lowering table).

**Ownership pass** (`agl-llvm/src/own.rs`, run per function body and lambda before emission,
on `agl-ir`). It finds, for each `Slot`, its **last uses**: a read after which no path reads
the slot again in its scope. A use inside a loop body is not a last use of a slot bound
outside that loop; a slot captured by a closure or passed `mut` after the read is not either.
The emitter then (a) **moves** a last use in an owning position: no retain, and the slot is
zeroed so its scope release is a no-op (null-safe release; a zeroed sum's counted fields are
null); (b) **releases early** a last use in a borrow position: released after its consumer,
slot zeroed (rule 1 allows release at last use; no handle exists yet, and the pass must never
mark a handle type, so rule 1's handle clause holds when handles arrive). Borrow positions take
no count at all (lowering table row read parameter). A `for` over a slot takes no traversal
count only when the slot cannot change during the loop: a `let` local, a read parameter or a
capture. Over a `var` or `mut` slot, or any other expression, the traversal is an owner (BK-15). A hidden switch `AGL_BUILD_NAIVE_COUNTS=1`, read by `agl-llvm`, turns the pass off
(every place read retained, every borrow released after) for the measurement only.

**Measurement.** `bench/714-counts/` (not a case): the 699 workload, a `Map<Int, Int>` of 16384
keys inserted, looked up and summed, in AGL; built with and without the pass, run 11 times
each, median and spread reported in the PR. BK-1 builds at `clang -O0`.

**Build order for builders.** (1) runtime: free, worklist, stats, static bit, release after
copy; (2) helpers and string out-pointers; (3) scopes, pending temporaries, exits, globals —
leak check green; (4) ownership pass, rule-3 cases, measurement.

## Errors and recovery

No diagnostics. A construct the release lowering cannot handle stays `NotCompiled` (BK-4); it
never emits a binary that leaks or double-frees. **Checked mode:** when `AGL_RT_STATS` is set,
`free` quarantines instead of freeing (the header is poisoned with a negative count and the
memory is never reused), and a retain or release that finds a count ≤ 0 writes
`agl: count error` to stderr and exits 3. An under-count then fails the case instead of
corrupting reused memory.

## Spec gaps

- **BK-18 release point.** End of the owner's scope, and at last use where the pass proves it
  (rule 1 permits); never for a handle. Pinned by 0033.
- **BK-19 static strings.** Bit 62 of the count marks a static object; bit 63 stays reserved.
- **BK-20 leak and copy counters.** `AGL_RT_STATS=<file>` writes `live`, `copies` (buffers,
  tree headers and nodes copied because shared) and `allocs` (every allocation); it also turns
  on the checked mode above. The compiled mode sets it for every case and asserts `live 0` on
  each that exits normally (status 0 or 1); not on traps (BK-5) or a closed stdout (status 2).
  A case may hold `build-stats`, `key value` lines the build's report must equal for the keys
  listed.
- **BK-23 traps release nothing.** Departure from "every exit releases … by a trap" until
  unwinding comes with #711/#712; pinned by 1050.
- **BK-21 freeing order.** Worklist, constant stack; supersedes BK-12's "never freed" half only.
- **BK-22 supersedes BK-15.** Counts are exact; rule 3 holds.
- The spec says nothing on what the build's heap limit counts: deferred with the limit.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `agl-run/0032-build-release-every-exit` | accepts | every exit releases: block end, `return`, `?` (Err and None, inside a `for` over a list, with a pending owned argument), `break`, `continue` (in a `for` over a list with a live alias), `return` in statement `if`/`match`; lists, maps, sets, strings, closures, `Seq`, boxes; a 10^6 box chain and a 10^6 `Seq` adapter chain freed (BK-21); `live 0` |
| `agl-run/0033-build-copy-then-push-linear` | accepts | rule 3 + BK-18: share then `push` 10000 times, alias gone at last use, block end, closure drop; `grow(mut xs, i)` in a loop; `var ys = make(); ys.push`; `build-stats` `copies 0` |
| `agl-run/0034-build-shared-then-unique` | accepts | Copies rows "several owners" and "had several, now one": list copied once, nested not; map path copied once; `build-stats` `copies 6` |
| `agl-run/0035-build-borrowed-slots` | accepts | owned vs borrowed slots: a read param, a `mut` param and a capture copied into a `var` then mutated; a `let`-bound match binding; `for` over a `var` that the body assigns and passes `mut` |
| `agl-run/0036-build-views-and-seq-share` | accepts | Copies rows views and `Seq`: `slice`/`trim`/`split`/`to_bytes` and a `Seq` pipeline over 10000 steps; `build-stats` `allocs` exact and independent of the step count |
| `agl-run/0037-build-counted-strings` | accepts | BK-19: built strings through maps, sets, records, closures, `Option` fallbacks, `Bytes.to_string`; an f-string's text so far released on a later part's `?` |
| `agl-run/0038-build-made-parts-held-past-try` | accepts | pending temporaries: made parts of a list, tuple, record, sum, assignment, `push`, `match` scrutinee and std member arguments held past a `?`; a field of a made value releases the value |
| `agl-run/1050-build-trap-skips-release` | rejects | BK-5/BK-23: a trap with live lists exits 101 with the `agl run` report; no leak assertion |
| all `agl-run` cases | — | `live 0` at exit and no count error in compiled mode (BK-20) |

## Departures

Accepted during the build, recorded in BK-18 and BK-22:
- A destructuring `let`, a `match` over a value the frame made, and a `for` over a `Seq` own the
  whole value in the scope; their bindings borrow from it.
- A `for` takes no traversal count over a slot its body never assigns, passes `mut` or moves
  (`own::mutated`); the IR has no `var` marker.
- Early release comes after the last statement of the block that mentions the slot, not right
  after the consuming expression; only plain `let` slots are moved or released early.
- Checked mode's quarantine is bounded (65536 objects or 256 MiB), so an under-count on an
  object freed before that window is not reported.
- Strings come back from the runtime through an out pointer, not by value (aarch64 returns a
  24-byte struct through sret anyway).

## Measurement

`bench/714-counts` (`Map<Int, Int>` of 16384 keys, 40 rounds, `clang -O0`, arm64, 11 runs):
with the ownership pass median 151.5 ms (150.2 to 279.2), with `AGL_BUILD_NAIVE_COUNTS=1`
162.4 ms (160.5 to 381.4): the pass removes about 7%. The maxima are one cold run each. This
compares the pass with the naive switch, not the slice with the build before it.

## Seen, not filed

- `agl fmt` drops the parentheses in `(if c { a } else { b }).len()`; the meaning is kept.
- `docs/status.md` still says collections, closures and `Float` are not compiled (stale since #713).
- `while let`, `guard let` and a tail `match` whose arms all `return` are refused under build.

- When #711 marks storage that crosses tasks, it must skip bit-62 static objects, which sit in
  read-only globals.

## Review

- spec-reviewer (design, b4d5b14b): fix-then-ship — 2 BLOCKER, 4 MAJOR, 3 MINOR, all fixed in the note
- spec-reviewer (review, 820f3795): fix-then-ship — 3 MAJOR (pending temporaries in aggregates and std arguments, coverage) and 3 MINOR fixed in f041e376
- rust-reviewer (review, 820f3795): fix-then-ship — 4 MAJOR fixed in f041e376; 3 MINOR: 2 fixed, 1 deferred (#724)
