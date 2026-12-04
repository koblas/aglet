# 029: Std math, list and bytes; nested `mut` overlap; cyclic constants

**Implements:** DOC-SPEC 13 (the `std.math`, `std.bytes` and `std.list` listings, rev 298), 5 (the
E0410 bullet, and Constants), 7 (left-to-right evaluation), 14 (the codes table, Types row).
**Picks up:** #97 (SL-2), #108 (IN-14), #105 (IN-8). **Status:** built (spec rev 299)

## Scope

Three approved rulings, all in the checker:

1. `std.math`, `std.bytes` and `std.list` get the listings of DOC-SPEC 13 and are closed: an
   unlisted member is the unknown-name error closed std modules already give, and each listed
   function or constant is typed.
2. E0410 extends through nested arguments: the root of a `mut` or `take` position (the receiver
   included) must not be passed `mut` or `take`, or assigned, anywhere inside another argument of
   the same call.
3. E0260: a constant whose initializer needs its own value, directly or through other constants.

Not in scope: the runtime of the new std functions (#94: `lower`/the interpreter report them as
unsupported, never panic); **E0261** (an initializer that traps), which needs compile-time
evaluation and belongs to #96. No test requires every code of the spec table to be registered
(`crates/agl-check/tests/conformance.rs` only checks the cases that exist), so E0261 is not
registered here and #96 gets a comment saying it owns it.

## Design

**Std listings.** Three new embedded files beside `string.agli`, `crates/agl-check/std/math.agli`,
`bytes.agli` and `list.agli`, holding the section 13 blocks with the prose spelled out (SL-13). The
interface grammar gains a bodiless constant: in interface mode `ConstDecl` may stop after its type
(`pub let pi: Float`); a source file still requires `= Expr`. `StdSigs` gains
`constants: HashMap<&str, HashMap<String, Ty>>`, filled from a module file's `ConstDecl`s;
`Lower::file` accepts `ConstDecl` only in a module file. `field_expr`'s `Target::Std` arm looks up
a constant after a function: `math.pi` is `Float`. In `std_lib::MODULES` the three modules become
closed, their `values` listing every function and constant; a unit test asserts that for every
module with an embedded file, `values` equals the file's functions plus constants, so the two
cannot drift. The membership check itself is the existing scope walk (`sm.values.contains`).

**Nested overlap (`capture.rs`, `overlapping_mut`).** After the existing top-level check, and only
if it found nothing, for each `mut` or `take` position P with place root R, walk the subtree of
every *other* position (receiver and arguments alike), not descending into a `Lambda`. A hit is:
- an `Arg` with `mut` or `take` whose expression's place root is R;
- a receiver in `mut_receivers` or `take_receivers` whose place root is R;
- an assignment (`=` or compound) whose target's place root is R.

Captured roots are skipped, as at the top level. The first hit in source order gives one E0410 at
the hit, with a related note at P; the call goes into `lin.overlaps` and the hit's place into a new
`lin.overlap_gives`. Calls are typed bottom-up, so a nested call's receiver sets are filled before
the outer call is judged. The linearity pass silences a give-away whose call is in `overlaps` (as
before) or whose place is in `overlap_gives`, so `f(mut h, g(take h))` is one E0410, while another
variable given away in the same nested call keeps its E0501.

**Cyclic constants (new `types/consts.rs`, run after the type pass).** The type pass already records
`(span, Reach::Item(it))` for every constant a body names, per unit. Edges run from the
`ConstDecl` holding the span (a binary search over declarations sorted by unit and start) to
each named constant: one node
per constant, package-wide, module-level and `impl` constants alike. Strongly connected sets come from an iterative Tarjan pass. A DFS with an explicit stack visits
constants in (unit, source) order (units are files sorted by path), and each constant's edges in source order; a back edge to a constant on the
stack closes a cycle. The constant whose initializer holds that back edge gets one E0260 at its
name, with a related note at the reference: "the constant `pong` needs its own value: its
initializer reads `ping`, which reads `pong`" (at most four links named, then "…"). The whole
strongly connected set is then done, so one set of cycles gives one E0260.

## Errors and recovery

- E0410 (nested): one per call, at the nested position. Nothing more for that call from the
  linearity pass. A captured root (E0420) is never reached, since lambdas are not entered.
- E0260 (new, registered, not provisional): one per strongly connected component of constants.
  Types are not affected (a constant's type is written), so nothing cascades.
- An unknown member of a now-closed std module: the existing closed-module error, once.

## Spec gaps (decisions)

1. **SL-2 → ruled (#97).** Replaced by the listing; the three modules are closed.
2. **SL-13 Prose lines in the new listings.** `sin`'s "also cos, tan, asin, acos, atan" becomes
   five `fn x(x: Float) -> Float` lines; `exp`'s "also ln, log2, log10" three more.
3. **SL-14 `atan2`, `hypot`, `gcd`, `lcm` break E0310** (two positional parameters of one type).
   A spec defect: ruling asked (#110). Typed as listed; E0310 judges package sources only.
4. **IN-14 → ruled (#108).** A change to the root of a `mut` or `take` position inside another
   argument is E0410. Order stays observable through the shapes of FL-19.
5. **FL-17 What the nested search finds, and where it reports.** Every `mut`/`take`/assignment
   combination, `take` inside `take` included (FL-15 keeps top-level `take` twice for E0501).
   One per call, at the first hit in source order, also when the hit precedes P.
6. **FL-18 What it does not count.** A nested read (`f(mut c, g(c))`, as the spec's
   `f(mut xs, xs.len())`), anything inside a closure, a captured root.
7. **FL-19 An outer read beside a nested change** (`plus(c, bump(mut c))`, a read receiver
   `c.plus(bump(mut c))`, `g(bump(mut c), bump(mut c))`). The sentence binds only `mut`/`take`
   roots, so all are accepted, which conflicts with "never observable". DOC-SPEC 7's left-to-right
   order defines what `plus` sees (the old `c`, pinned in `test/0003`). Ruling asked (#111).
8. **IN-8 → ruled (#105).** **CN-1 A cycle through a function body** is not E0260 yet: only
   constant edges are followed. Such a constant does need its own value; the compile-time
   evaluator of #96 owns reporting it (with E0261).
9. **CN-2 Which constant closes the cycle.** The DFS above, so for `ping = pong`,
   `pong = ping + 1` it is `pong`; across files, path order decides.
10. **CN-3 Syntactic reading inside an initializer.** Any name of the constant counts, in an
    untaken branch too: judging which branch runs is evaluation, #96's.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0064-std-math-bytes-list` | accepts | every new function and constant typed; `list.unzip` tuples; `math.sin` as a value; SL-14 positional calls |
| `check/1166-std-closed-modules` | rejects | `math.tau`, `list.flatten`, `bytes.len` (E0199); bad arguments (E0200); `math.pi()` |
| `check/0065-nested-mut-reads` | accepts | nested reads, other roots, closures not entered, FL-19 `outer_read` |
| `check/1167-nested-mut-overlap` | rejects | the spec's two examples, depth, `mut self` and `take self` receivers, field assignment in an `if`, several hits (one E0410), hit before P, captured root (E0420 only), `take` inside `mut`/`take`, `mut` inside `take`, an unrelated E0501 kept |
| `check/0066-constants-acyclic` | accepts | forward references across modules, impl constants, a function path (CN-1) |
| `check/1168-cyclic-constants` | rejects | self-cycle, `ping`/`pong` (at `pong`), two cycles sharing `hub` (one E0260), `reader` (none), `gated` (CN-3), across two files, impl constants |
| `test/0003-more-forms` | runs | `mut_beside_nested_mut` replaces the moved case; `read_argument_is_read_first` (FL-19) |
| `test/1002-faults` | runs | `cyclic_constant` moved to `check/1168`; `too_big` (E0261, #96) stays |
| `check/0012-pub-members`, `check/0061-std-methods` | as before | an open module's member now uses `std.service` |

A cross-module cycle cannot be written: the import graph is acyclic (E0154), so module `a`
reading `b.y` while `b` reads `a.x` is that error alone.

## Review

- spec-reviewer (design, c9e4015): fix-then-ship — 4 MAJOR fixed (SL-14 ruling #110, CN-1 recast as #96's, CN-3 recorded, receiver hit cases), MINORs fixed (cases, narrower give-away silencing, CN-2 order, header); FL-19 ruling #111
- spec-reviewer (review, 2043ac5): fix-then-ship — 3 MAJOR fixed (FL-19's resource shape pinned and added to #111, CN-1 run-time stop pinned in `test/1002`, SL-14 rejecting line), 4 MINOR fixed (receiver wording, `Grid.w` naming, `…` form pinned, `parse/1087`)
- rust-reviewer (review, 2043ac5): fix-then-ship — 1 MAJOR fixed (nested search was quadratic in call chains: change sites are now indexed by root and span, 16,000-call chain 26s → 0.6s), MINORs fixed (parser test exactness, long-cycle case, name cloning, std-constant assignment pinned)
- rust-reviewer (review round 2, d530582): fix-then-ship — 1 MAJOR fixed (positions after a top-level overlap were not recorded as change sites; `check/1167` `inner_overlap`)
