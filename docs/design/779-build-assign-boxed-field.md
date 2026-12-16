# 779: compile assigning a boxed field with `agl build`

**Implements:** DOC-SPEC statements (`place = expr`, spec cache rev841 line 615), DOC-SPEC 10
"Memory" rules 1 and 3 and the "Copies" table (lines 1040–1071). **Status:** built

## Scope

`agl build` compiles an assignment whose place passes through, or ends at, a boxed field: a
record field whose type reaches its own declaration (`emit.rs` `boxed`, BK-12), such as
`n.next = None` on `type Node = { value: Int, next: Option<Node> }`, or `e.head.val = 5` where
`head` is boxed. The place may start at a `var`, a `mut` parameter or `self`, as BK-30 already
allows for unboxed fields. Output matches `agl run`; the leak check stays at zero.

Left out: a `mut` receiver or `mut` argument whose place passes through a boxed field
(`x.b.items.push(1)`) stays refused under BK-4. The same fix applies there (evaluate the other
arguments, then walk and make unique), but it touches every `mut`-member call site in
`agl-llvm`, which other build slices are editing at the same time. Tracked as deferred issue
#781, cited on its `build-skip` line.

## Design

Layout is unchanged (emit.rs header): a record sits inline in its slot; a boxed field holds a
pointer to a box `{ i64 count, payload }`, payload at +8. Copying the record retains its boxes,
so after `var m = n` both share each box.

- **Runtime, `crates/agl-rt`:** `agl_rt_box_unique(slot: *mut *mut u8, size: i64, retain: Retain)`
  next to `agl_rt_list_unique`. When `count::owners(*slot) > 1` it allocates a box of
  `size + 8`, sets its count to 1, copies the payload bytes, calls `retain` on the new payload so
  the boxes and buffers nested in it gain an owner, stores the new box in `slot`, counts the
  copy (`count::copied`) and releases the old box with `count::release_shared`. With one owner it
  does nothing, so the write is in place (Memory rule 3). Only the box's own bytes are copied;
  nested buffers are shared (Copies table, "Mutating a value that has several owners").
- **Emit, `place_slot` (`emit/list.rs`):** gains a mode for assignment. When a field on the path
  is boxed, it computes the field's address, calls `agl_rt_box_unique` on it with the payload's
  size and the payload type's retain function pointer from `retain_fn` (as
  `agl_rt_list_unique` gets it, `emit/list.rs` around line 333), loads the box pointer and
  continues at `box + 8` with the field's type. This covers a boxed field in the middle of the
  place and at its end. In the other mode (a `mut` receiver or argument) a boxed field is still
  refused.
- **Emit, `Stmt::Assign` with fields (`emit.rs`):** evaluates the right-hand side (`eval`, `own`,
  `coerce`) **before** walking the place. `eval` and `coerce` need the place's type, so
  `place_slot` splits in two: a type-only walk that emits nothing (`place_ty`), used first, then
  the emitting walk that makes boxes unique and yields the address. Otherwise `n.next = keep(n)` could retain the box after
  it was made unique and the write would show through `m`'s copy. Walking a place has no visible
  effect, so the order is not observable otherwise. The old value at the address is then released
  as today (`release_at` when the root is owned) and the new one stored.

- **Emit, pattern bindings (`emit.rs` `match`, `while let`, `Fn::hold_binds`):** when the
  scrutinee reads a place whose root is in `mutable` (a place the body may assign;
  `emit/list.rs` `read_root`, shared with `reads_place`), each counted binding the pattern makes
  is retained once the pattern matches, and released on every exit from the arm or pass. The
  scrutinee itself is not retained: a `_` keeps nothing alive, so an overwritten handle is still
  released at the assignment (rule 1) and an arm that mutates the place copies nothing. Without
  this, `match n.next { Some(m) => { n.next = None; use(m) } }` frees `m`'s nodes while `m`
  is live. The same use after free exists on `main` for an unboxed field (`l.head = None`
  under `match l.head`); the fix covers both, so this slice owns it.
- **Marked storage (GT-7, IMP-27):** a write in place into a box calls `mark_into(box, at, t)`
  after the store, as `push` and `append` do (`emit/list.rs` around lines 1009 and 1026), so a
  box that crossed a channel marks what it now holds. Pinned by an IR-count unit test like
  `emit.rs` around line 4729.

The interpreter (`agl-interp` `write_place`, `Arc::make_mut` per field) is the reference this
matches.

## Errors and recovery

No diagnostic. The BK-4 refusal "writing the field `…` in place" stays for the `mut` member
path only.

## Spec gaps

None new. BK-30's "Not built: assigning through a boxed field" clause becomes built; the row is
amended by a new decision row (the file merges by union, so the old row is not rewritten):
assigning a field through a boxed field copies that box once when it is shared, otherwise writes
in place; the right-hand side is evaluated before the place is made unique. When the place ends
at a shared boxed field, the box is copied (payload retained) and then the old payload released,
rather than a fresh box allocated: one path for every position, and it shows as one copy in
`build-stats`. A pattern binding read from an assignable place is retained for its body; the
scrutinee is not. A copy of a marked box is marked (`count::carry`, GT-7), which may over-mark
but never under-marks.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `agl-run/0122-build-assign-boxed-field` (renamed from `…-not-built`, off `build-skip`) | accepts | `n.value = 3; n.next = None`, prints `3 1` |
| `agl-run/0210-build-assign-boxed-field-shared` | accepts | a copy keeps its old values when the place passes through or ends at a shared box: local, `mut` parameter, `self`, lambda `mut` parameter; `x.t.u.k` through two boxes (outer unique, inner shared, then both shared); RHS that reads the place (`keep(r)`) and RHS that rewrites it (`reset(mut x)`); a 10^5-node chain built by assignment and cut (leak check) |
| `agl-run/0211-build-assign-boxed-field-unique` | accepts | `build-stats` `copies 1`: 1000 in-place writes copy nothing; a box shared with a live copy is copied once; after the copy is released the write is in place again |
| `agl-run/0213-build-assign-under-pattern-binding` | accepts | `match`/`while let` bindings read from the place survive the body's assignment, through a boxed and an unboxed field |
| `agl-run/0214-build-assign-boxed-field-releases-handle` | accepts | the last `Receiver` in the dropped node is released at the assignment: the next `send` gives `Closed` |
| `agl-run/0212-build-mut-member-boxed-field-not-built` (on `build-skip` citing #781, `build-stderr`) | rejects | `x.b.items.push(1)` through a boxed field stays refused under BK-4, its message pinned |
| `agl-run/0215-build-binding-outlives-assigned-place` | accepts | a binding copied after the assignment (`let k = m`) touches live nodes; `count error` without retention |
| `agl-run/0216-build-pattern-wildcard-releases-at-assign` | accepts | `Some(_)` under `match`/`while let`, boxed and unboxed: the overwritten `Receiver` is released at the assignment (`Closed`); a `Some(h)` binding keeps it (`ok`) |
| `agl-run/0217-build-pattern-no-binding-copies-once` | accepts | `build-stats` `copies 0` for 20000 pushes under a binding-free `match` |
| `agl-run/0218-build-pattern-binding-early-exits` | accepts | `?`, `return`, `break`, `continue` out of a retained body, and an `x.next?` scrutinee; leak-checked |
| unit tests | — | `emit.rs`: an in-place write into a box emits `mark_into`; a wildcard arm retains nothing. `agl-rt`: box copied once when shared, kept when unique; a copy of a marked box is marked; a static box is copied and left as it was |

## Seen, not filed

(none)

## Review

- spec-reviewer (design, 4c22c776): fix-then-ship — 1 BLOCKER (pattern binding freed by assignment) and 5 MAJOR (GT-7 marking, nested, RHS, lambda root, handle timing) folded into the note; 2 MINOR folded in
- spec-reviewer (review, dd852cae): fix-then-ship — 1 MAJOR (whole-scrutinee retain kept an overwritten handle alive) fixed in b150176b; 3 MINOR fixed in b150176b
- rust-reviewer (review, dd852cae): fix-then-ship — 2 MAJOR (quadratic copies under a binding-free match; early exits unpinned) fixed in b150176b; 1 MINOR fixed, 1 MINOR deferred (#781)
- spec-reviewer (review round 2, b150176b): ship
- rust-reviewer (review round 2, b150176b): ship
