# 420: `min`/`max`/`abs`/`clamp` in bounds, every bound typed, decode reach through an impl's parameter

**Implements:** DOC-SPEC 4 (integer methods), 5 (constants, E0260 reach), 12 (refinements, interval
table), 13 (`decode` checks the refinement). **Pitfalls:** none specific.
**Status:** built

Follows design 406. Closes #420 (TL-11g), #421 (SR-G2b), #422 (TL-11h), #430 (TL-11i).

## Scope

1. **#420.** A bound folds through `a.min(b)`, `a.max(b)`, `a.abs()`, `a.clamp(low: l, high: h)`
   on folded integer operands (DOC-SPEC 12: "the matching bounds").
2. **#421.** Every refinement bound that is not a literal and does not fold is typed, with its
   errors at the bound and the declaration bad (IV-19), before any use is judged.
3. **#422.** A method of `impl<T: Json> Holder<T>` that decodes `T` reaches the refinements of
   the receiver's type argument at each call: already so; pinned, no code.
4. **#430.** The instance-reach fixpoint runs as a worklist.

Out of scope: `Float` `min`/`max`/`abs` (stay IV-9, now typed); E0700 elision (`types/infer/interval.rs`,
another slice); a constant whose initializer has a type error read by a bound stays IV-9 with E0700
at uses (the root diagnostic is at the constant, as in 406).

## Design

**Method folding (#420), `lower/mod.rs`.** `fold_node` gains a `CallExpr` arm: callee a
`FieldExpr` whose call has exactly the std shape (DOC-SPEC 4): `min`/`max` with one unlabelled
argument, `abs` with none, `clamp` with `low:` then `high:` in that order. Any other shape
(`clamp(high:, low:)`, `min(other: 3)`, `clamp(0, 10)`) → `Unknown`, so #421 types it and reports
its E0200. Receiver and arguments
fold at the same `FoldAt` as `+`'s operands, so E0200/E0201/E0710 at a leaf behave alike. A new
`Step::Method(member, at)` pops them: `min`, `max`; `abs` by `checked_abs`; `clamp` as
`max(low, min(x, high))`, as the native computes it (so `low > high` stays defined). Results go
through `int_result` (bound: mathematical integers, `i128` overflow is E0201; inside a constant's
initializer: outside the root is `Misfit`, whose root diagnostic is the interpreter's E0261, as
for `+`). Failure precedence as `apply`: `Bad` left-first, then `Misfit`, else `Unknown`. A
`Float` operand → `Unknown`. A receiver that is a constant of a non-numeric root → `Unknown`, not
E0200: a user type's `min` may return the bound's type, and #421 types it. Budget unchanged
(`FOLD_LIMIT`). `interval.rs` reads `bound_int`, so it sees the new values with no edit there.

**Typing every bound (#421), `types/refine_decl.rs`, `types/infer`, `lib.rs`.**
- `refine_decl::check` returns, in `Checked`, the bounds left to type: `(unit, decl, node, root)`
  for each bound of a rooted, non-cyclic declaration with no earlier error inside its range, that is
  not a literal and whose `folded_bound` is `Unknown`, even when the declaration's other bound made
  it bad (`(1 / 0)..=text()` reports E0710 and E0200). Literals are typed by SR-G2 and folded forms by TL-11f, so with this
  every bound is typed exactly once and no error is reported twice.
- New `infer::type_bounds(env, unit, res, bounds, phase, out) -> HashSet<(usize, u32)>`: one
  `Walk` per unit; for each bound, scope `env.decl_scope(unit, decl)`, one synthetic frame
  expecting `Ty::Prim(root)`, `tree.preorder_from(node)` through `enter`/`leave`, then the same
  post-walk steps as `check_file` (`check_bound_uses`, `check_wrapped_calls`, `late_conversions`,
  literal settling and reports, …). Reach output is dropped (`consts::refine_edges` models bounds).
  It returns each declaration whose bound added an error other than E0010 (IV-19 excludes E0010).
- **Two phases**, so no bound is judged against a bad set that is still growing:
  - *Type* (phase 1, every unit): everything but `settle_refine_sites`; its diagnostics are kept,
    its declarations join `env.bad_bounds`.
  - *Judge* (phase 2, every unit, after phase 1 for all units): walks the same bounds again with
    the final bad set and keeps only what `settle_refine_sites` reports (E0700 at `200` in
    `0..=g(200)`, `g(x: Pct)`); those declarations join `env.bad_bounds` too. A value at a type
    whose bound is bad stays quiet (IV-19). Phase 2's new bad declarations do not feed back into
    other bounds' phase 2 (one level; recorded in SR-G2b).
    A bound with a phase-1 error is not walked again: its error is the root cause.
- **N-17.** E0199 once per name per file (bounds are typed first, so it lands at a bound; a later
  bound reusing the member path is bad too, as IV-19d): the set of reported members lives across walks of one
  unit (the pre-pass seeds `check_file`'s `Walk`, through a per-unit `RefCell` in `Env` or
  returned and passed in), so `0..=Int.nope` and a body's `Int.nope` report once.
- `lib.rs`: after `env.mismatched` is set and before the `check_file` loop, the two phases over all
  units (`resolved[i]` there). A few lines near `refine_decl::check`, away from `foreign::check`.
- The expected type is the bound's **root** (`Int` for `len`), not the base: the fold reads at the
  root (TL-11f), and a `lim(): Int` bound of a `Pct` base is accepted. The issue's "base" is read as
  TL-11f does.

**Impl decode reach (#422): no code.** The issue's `Holder<Box>.load()` cannot be written: a path
names a type without arguments (`Money.usd(200)`, DOC-SPEC 5), and a decode needs `T: Json`, so
the impl's `T` is bounded. Every call that can be written, an associated function (`Holder.load(x)`),
a method on a value (`h.direct()`), through `self`, or taken (`let f: fn(Option<B>) -> Int =
Holder.load`), instantiates the impl's parameters as inference variables, which
`record_bound_uses` already writes to `facts.targs` (infer.rs ~2774); `instance_reach` and
`instance_edges` then reach the decoded refinements. Checked on main at e3f9399c: each such site is
E0260 today. The slice pins it with `0086` and `1274` and records TL-11h. Not covered: an impl
method reached through an interface bound (`fn via<H: Loader>(h: H)`), whose dispatch edge carries
no type arguments: deferred, #442 (done in design 442).

**Worklist (#430), `types/consts.rs`.** `instance_edges` indexes instances by callee; a queue
starts with every instance; popping one adds its parameters to `decodes[from]`, and when that grows
pushes every instance whose callee is `from`. Same sets, so the same edges.

## Errors and recovery

No new codes. New sites: E0200/E0201/E0710 at a leaf of a method bound; any type-pass error (E0199,
E0200, E0010-class errors from the walk) at a bound that does not fold, once per bound, the
declaration then bad with no E0700 at uses. E0260 through generic impls is pinned, unchanged.

## Spec gaps

- **TL-11g.** `min`, `max`, `abs`, `clamp(low:, high:)`, in the std shape only, fold on folded
  integer operands; `clamp` as `max(low, min(x, high))` (no `requires low <= high` in DOC-SPEC 4). `Float` forms stay IV-9. Amends TL-11f.
- **SR-G2b.** A bound that neither is a literal nor folds is typed at the base's root (`Int` for
  `len`; a `lim(): Int` bound of a `Pct` base is accepted), before uses are judged; an error other
  than E0010 there makes the declaration bad (IV-19). Refined values inside bounds are judged after
  every bound is typed, one level. Amends SR-G2.
- **TL-11h.** E0260 reach through a generic impl's parameter, fixed at each call site by
  inference (associated function, method on a value, through `self`, taken). Not through an
  interface bound (#442). Amends TL-11e.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0085-refinement-bound-methods` | accepts | `50.min(60)`, `cap.max(10)`, `(-cap).abs()`, `cap.clamp(low: 0, high: 10)`, `Int8.max_value.min(100)` in an `Int8` bound, a constant `50.min(60)` read by a bound, a `String len` bound; `cap.clamp(low: 60, high: 10)` is 60 (`low > high`); values at the ends proved; `0..=lim()` (`lim(): Int`), a `Pct` base with a `lim(): Int` bound, a `Float` `1.0.min(2.0)` bound, each with no use: nothing |
| `check/1268-refinement-bound-method-errors` | rejects | value past a method range (E0700); empty and past-base method ranges (E0201); `0..=5.min(1.5)` (E0200 at the leaf); `0..=10.min(5 / 0)` (E0710); `i128` overflow in an argument (E0201); `Int8 in 0..=Int8.min_value.abs()` (E0201); `cap.clamp(high: 10, low: 0)`, `cap.min(other: 3)`, `cap.clamp(0, 10)` (E0200 by #421); no E0700 at their uses |
| `check/1276-refinement-bound-method-constant-fault` | rejects | `let c8: Int8 = Int8.min_value.abs()` read by a bound: its E0261 (a clean package, TL-5), the bound quiet, its use not judged |
| `check/1273-refinement-bound-type-errors` | rejects | `0..=Int.nope`, `0..=Natural.max_value` (E0199), `0..=lim()` with `lim(): String` (E0200), `String len 0..=text()` (E0200, the `Int` root), each with and without a use, no E0700 at uses; `r + 1` from such a type and `-5` at it quiet (IV-19b, IV-19c: a site whose own chain is bad); `Int.nope` in a bound and a body: one E0199 (N-17); `0..=g(200)` with `g(x: Pct)`: E0700 at `200`, its uses quiet; `(1 / 0)..=text()`: E0710 and E0200; `0..=Int(5)`: E0010, its use (`9`) still judged; `0..=lim()` (`lim(): Int`) and a `Float` `1.0.min(2.0)` bound keep E0700 at a use (IV-9) |
| `check/0086-decode-impl-param-reach` | accepts | `Holder.load(no_box())` and `h.count()` with no cycle (green on main) |
| `check/1274-decode-impl-param-cycle` | rejects | E0260 through `Holder.load(x)`, `h.count()` then `self.peek()`, and a taken `Holder.load` (green on main) |
| `check/1275-decode-generic-chain-cycle` | rejects | E0260 through a chain of 40 generics declared callee-last (worklist order; green on main) |
| `check/1222`, `0057` | unchanged | the worklist gives the same edges |

## Review
- spec-reviewer (design, round 1): fix-then-ship — 6 MAJOR fixed in the note (two-phase bound typing with post-walk steps, N-17 set shared, exact std call shapes, cases for TL-11g and SR-G2b); interface-bound reach deferred (#442); 2 MINOR fixed (E0010 excluded, both ends typed)
- spec-reviewer (review, d0db5224): fix-then-ship — 4 MAJOR fixed in 0c155211 (phase 1 drops refined-value judgments, a bound reusing a reported member path is bad, bounds-first N-17 recorded, user-type receiver pinned); 3 MINOR: precedence pinned (fixed), stale rows cross-referenced (fixed), unlisted forms' bounds deferred (#446)
- rust-reviewer (review, d0db5224): fix-then-ship — 3 MAJOR fixed in 0c155211 (same phase-1 cascade, receiver guard and `call_method` arms pinned); 2 MINOR fixed (worklist test covers a cycle and a diamond, `binary_search` in `retain`)
- spec-reviewer (review round 2, 0c155211): ship
