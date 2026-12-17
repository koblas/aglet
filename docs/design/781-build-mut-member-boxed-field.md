# 781: compile a mutating call through a boxed field with `agl build`

**Implements:** DOC-SPEC 10 "Memory" rule 3 and the "Copies" table, for a `mut` receiver or
`mut` argument (DOC-SPEC calls, `mut` arguments). Follows design 779 and BK-61. **Pitfalls:**
IMP-27 (marked storage). **Status:** built

## Scope

`agl build` compiles a `mut` receiver or `mut` argument whose place passes through a boxed
field (BK-12): `x.b.items.push(1)` where `b`'s type reaches `x`'s, a tree member
(`x.b.m.insert(k, v)`), a `mut self` method (`x.b.grow(5)`), a call to a function or a function
value with `mut x.b.items` or `mut x.b`, and `Reader.fill`/`read_into` with `mut x.b.buf`. Output
matches `agl run`; the leak check stays at zero. The last BK-4 refusal "writing the field `…` in
place" goes. Also the #779 cleanup: one place walker, no type-only twin, no `boxes` flag.

## Design

- **One walker (`emit/list.rs`).** `place_path(p, loc) -> Path` walks the place's fields once
  and emits nothing into the block: per field its index, the record's LLVM type and, for a
  boxed field, the payload size and retain function (`retain_fn` may add a module helper, not a
  block line). `Path` carries the place's type. `place_at(&Path) -> (at, last)` emits the GEPs,
  calls `agl_rt_box_unique` on each boxed field outside in, and returns the address and the last
  box, as `walk_place(…, true)` does today. `place_ty`, `assign_slot`, `walk_place` and its
  `boxes` flag go. `Stmt::Assign` becomes `place_path`, eval the right-hand side, `place_at`.
- **Order: other arguments first.** As for assignment (BK-61), every value argument is
  evaluated before the place is made unique, so an argument that copies part of the place
  makes its boxes shared first and the write copies them. In
  `x.c.d.xs.push(A(c: x.c, w: 1))` the argument retains box `c`; the walk then copies `c`
  (retaining `d`) and then `d`, so the pushed `A` keeps the old, empty `xs`. Walked first, `c`
  and `d` would still be unique, the push would land in place and `x.c.d.xs` would hold an `A`
  pointing back at the same box: a cycle, a wrong count and a leak. The checker already
  rejects passing the root itself beside `mut` (`call-arguments-overlapping`), and two `mut`
  arguments on one root, but not a value built from the root.
  - `list_member` / `list_write`, `tree_write`: the receiver's `Path` gives the element and key
    types; arguments are evaluated; then `place_at` gives the slot the member writes.
  - `call` (`emit.rs`) and the call of a function value (`closure.rs`): a `mut` argument's
    `Path` is taken in its position, value arguments are evaluated in order, then each `mut`
    argument's `place_at` is emitted in argument order and its operand filled in. The checker
    keeps two `mut` arguments from overlapping, so their walks do not interact.
  - `stream.rs` (`fill`, `read_into`, `drain`): already walk `buf` after `max`; the receiver is a
    resource, whose record is never shared, so `place_slot` = `place_path` then `place_at` there.
- **Marked storage (GT-7).** Every write through a place whose path has a box ends with
  `mark_into(last, at, t)` on the place, as assignment does (BK-61): list and tree members,
  stream members and calls alike, emitted once the member or call is done. A member may store an
  unmarked copy (`agl_rt_list_unique`, the tree's `unique` and `read_into`'s fresh buffer do
  not carry the mark), and a callee's stores through its `mut` parameter never mark, so without
  this a marked box would reach unmarked storage. The mark stops at storage already marked, so
  a repeated write costs one sign test. Only the box's own task holds the box while the write
  runs (it is unique after `place_at`). Nested calls need nothing more: each level whose own
  path passes a box marks after its write, and a level whose path has none stores into storage
  its caller marks when the call returns.
- **An argument that leaves.** When an argument evaluates to `Never` (a trap, `?`, `return`),
  the call returns before any `place_at` is emitted, so no box is copied.

The interpreter (`agl-interp` `write_place`, `Arc::make_mut` per field) is the reference.

## Errors and recovery

No diagnostic. The BK-4 refusal for a boxed field on a `mut` path is removed; no other refusal
changes.

## Spec gaps

None new. BK-61's last clause ("a mutating call through a boxed field stays refused") becomes
built; a new row BK-77 amends it: a `mut` receiver or argument through a boxed field makes
each box unique after the call's other arguments are evaluated, even when the callee writes
nothing (the box copy counts in `build-stats`; the "Passing an argument: None" row is about
buffers, not the box); the place is marked after the write when its last box is marked.
Evaluating the value arguments first does not break "strict and left to right": the overlap
rule keeps any argument from depending on the order (spec line 447), and walking a place has
no other visible effect.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `agl-run/0212-build-mut-member-boxed-field` (renamed from `…-not-built` as 779 renamed 0122; BK-61 keeps the old name, the file being add-only, and BK-77 cites the new one; off `build-skip`, `build-stderr` gone) | accepts | the issue's example: `x.b.items.push(1)` prints `1 0`; `y` keeps its list |
| `agl-run/0250-build-mut-call-boxed-field-shared` | accepts | a copy keeps its old values for each form: `push`, `pop`, `replace`, `remove`, `append`, `Map`/`Set` `insert` and `remove`, `mut self` method, function `mut` list and record argument, lambda `mut` argument, through two boxes; an argument that reads the place (`push(x.b.items.len())`) |
| `agl-run/0251-build-mut-call-argument-first` | accepts | `x.c.d.xs.push(A(c: x.c, w: 1))` prints `1 0` (the wrong order prints `1 1` and leaks a cycle); the same through a function's `mut` argument, `Map.insert` and a lambda's `mut` argument; leak check |
| `agl-run/0252-build-mut-call-boxed-field-unique` | accepts | `build-stats` `copies 0`: 1000 pushes, `mut` calls, map inserts and `fill`s through an unshared box copy nothing |
| `agl-run/0253-build-read-into-boxed-field` | accepts | `read_into`, `Reader.fill` and `Memory.fill` with `mut x.b.buf`: a copy keeps its old bytes |
| `agl-run/0254-build-mut-call-boxed-field-marked` | accepts | a record in `task.locked` written through `s.b` by a member, a `mut` list argument and a whole-record `mut` argument from two tasks; reads before and after; leak-checked |
| `agl-run/1220-build-mut-call-argument-traps` | rejects (traps) | `x.b.items.push(top + 1)` overflows in the argument: the trap and its trace match `agl run`, exit 101, `y` unchanged; pins that the trap matches `agl run` (the order itself is pinned by 0251) |
| unit tests | — | `emit.rs` IR counts: a `mut` argument and a list member through a box each emit `mark_into` after the write; none without a box |

## Seen, not filed

- Newtypes are refused whole by `agl build` ("the type `Ids` is not compiled yet"), so `mut x.b.ids.value` stays refused for that reason.

## Review

- spec-reviewer (design, 14e22fc3): fix-then-ship — 3 MAJOR (member copies unmarked in a marked box; no marked-storage case; stream forms uncased) and 3 MINOR folded into the note
- spec-reviewer (review, 24a54fa6): fix-then-ship — 2 MAJOR (tree and lambda order unpinned; lambda and stream marks unpinned) fixed in 4619d53f, 40c2b3b8; 2 MINOR: `copies` pinned on 0250, 1220's claim reworded
- rust-reviewer (review, 24a54fa6): fix-then-ship — 1 MAJOR (marks for function values, streams, tree `remove` untested) fixed in 4619d53f; 4 MINOR fixed in 40c2b3b8 (operand patch in one helper, `place_slot` pair, refusal text, `move_field` on `place_path`)
