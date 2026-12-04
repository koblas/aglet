# 030: Labeled std.math pairs; argument order never observable

**Implements:** DOC-SPEC 13 (the `// std.math` block, rev 300), 5 (the E0410 bullet, rev 303), 7
(left-to-right evaluation), 14 (E0410's explain text).
**Picks up:** #110 (SL-14), #111 (FL-19), #113 (FL-22), #116 (FL-23), #117 (FL-25). **Follows:** design 029. **Status:** built (spec rev 303)

## Scope

Two approved rulings, both in the checker:

1. **#110.** `atan2(y: Float; x: Float)`, `hypot(x: Float; y: Float)`, `gcd(a: Int; b: Int)`,
   `lcm(a: Int; b: Int)`: the second parameter is labeled, so E0310 holds in std too.
   `math.atan2(dy, x: dx)` is accepted; `math.atan2(dy, dx)` is the E0200 a missing label gets
   today ("this call does not match …", rendering the labeled signature).
2. **#111.** An argument *changes a variable while it is evaluated* when it passes it `mut` or
   `take` to a nested call, or assigns it. No other argument of the same call, the receiver
   included, may read, change, or pass `mut` or `take` a variable with the same root (E0410).
   `f(mut xs, xs.len())` stays accepted: no argument changes `xs` while it is evaluated.

Not in scope: the std.math runtime (#94); a machine-applicable fix (see FL-21).

## Design

**Std text.** `crates/agl-check/std/math.agli`: `,` → `;` in the four signatures, so E0200 and the
signature rendering follow. The std text never goes through the per-file E0310/E0311 pass, so a
unit test (`std_signatures_keep_the_parameter_rules`) runs both rules over every lowered std
signature: it is the rejecting pin that keeps the ruling true for later std lines.

**E0410 (`capture.rs`).** The top-level check (two direct positions on one root) is unchanged and
still runs first; at most one E0410 per call. The nested check (`nested_overlap`) is rewritten:

- A new name index, `name_sites: BTreeSet<(Root, start, node)>`, filled in `name_expr` for every
  name that resolves to a local or `self` (closures included). With the root-keyed change-site
  index of 029 (unchanged), "the first change of *R* inside *X*" and "the first name of *R* inside
  *X*" are range queries.
- **Candidate roots, small to large.** Let *L* be the position with the widest span. A conflict
  needs two positions, so at least one is not *L*, and that one names the root. The roots named
  in every position but *L* are collected by an AST walk of those positions only; the walk
  enters closures, since a capture is a read (FL-20). Per call the
  cost is the size of its smaller positions times a log, so a receiver chain or a deep nest stays
  near-linear (029's 16,000-call chain; a unit test pins a chain with a nested `mut` per level).
- For each candidate root *R* (skipped when captured at the call, or `self` in a closure, as
  now), each position *A* with a change site of *R* inside it (outside closures *A* holds, and not
  a site an earlier E0410 used), and every other position *B*: *B* *touches* *R* when, in order,
  1. *B* is itself a place with root *R* (any mode) → that place;
  2. a change site of *R* sits inside *B* (outside closures) → the site;
  3. a name with root *R* sits anywhere in *B*, closures included → that name (FL-20).
- Each conflict is ordered by its later position, then its node there. The first is reported:
  **one E0410 per call, at the node in the later of the two positions**, related note at the node
  in the earlier one.
- **No repeat of one root cause.** Each change site an E0410 names leaves the change-site index,
  so later (outer) calls do not see it and lookups stay cheap: `set(mut c, plus(c, bump(mut c)))` is one E0410, from `plus`.
- **No E0501 cascade.** As now the call joins `lin.overlaps` and each site's place
  `lin.overlap_gives`. New: the span of every position but *A* joins `lin.overlap_quiet` (per root, merged disjoint
  spans, so a chain of reports stays near-linear), and the
  linearity pass reports no E0501 at such a name. So `pair(give(take h), b: h)` and
  `g(give(take h), give(take h))` are one E0410 each, while another resource used in *B* keeps its
  E0501. Top-level `both(take h, b: take h)` stays E0501 (FL-15): no argument changes `h` while
  it is evaluated.
- After judging, the call's own `mut`/`take` positions become change sites for the calls around
  it (unchanged), and every assignment is still a site.

Message: "`c` is {now} here, and {before} earlier in the same call: an argument that changes a
variable must be the only one in its call to use it, so that the order arguments run in cannot
matter; {fix}", where `now` and `before` are "passed as `mut`", "passed with `take`", "passed as
`mut self`", "assigned", "passed by read", "read as the receiver" or "used" (a bare name), with
"inside an argument" or "inside the receiver" when nested, and the fix is "make the assignment
before the call" when an assignment is involved and "bind the inner call with `let` first"
otherwise. The explain text of E0410 gains the new sentence and examples.

## Errors and recovery

One E0410 per call. A nested call's own E0410 still records its positions, so the outer call may
report a second, separate root cause (`inner_overlap`, design 029). A captured root is E0420 only.
No types change, so nothing cascades.

## Spec gaps (decisions)

1. **SL-14 → ruled (#110).** Replaced by the ruling; the four signatures are labeled.
2. **FL-19 → ruled (#111).** Replaced by the ruling; all five spec examples are E0410. IN-14 now
   says order is unobservable through a variable the arguments share, and still observable
   through operands (FL-22, since ruled by #113) and capability effects (DOC-SPEC 7, left to right). FL-4 (a
   computed read counts beside a change) and FL-18 (a read inside a closure counts) are amended.
3. **FL-17 amended: where it reports.** "At the second argument involved": the node in the later
   of the two positions, so `put(bump(mut c), mut c)` now reports at `mut c` (029 reported at the
   hit) and `fresh(mut c).absorb(mut c)` at the argument, not the receiver.
4. **FL-20 What counts as a read in *B*.** Any name with root *R*, at any depth, a nested read
   (`plus(c.n + 1, bump(mut c))`) and a closure's capture (`g(fn() { c.n }, bump(mut c))`, the
   closure copies `c` when it is made) included. Both make the order observable. A read inside
   *A* itself is fine (one argument runs in its own order).
5. **FL-21 No machine fix.** Hoisting the inner call into a `let` is unsafe in general: it may sit
   under a branch, in a loop condition, or after an earlier argument's effects. The message names
   the fix instead.
6. **FL-15 amended.** Top-level `take h` twice stays E0501; a `take h` inside an argument beside
   any other use of `h` in the same call is E0410.
7. **FL-22 → ruled (#113, rev 301).** Operators' operands and list and tuple elements are
   sequences too: a `BinExpr`, `ListExpr` or `TupleExpr` runs the same nested check after its
   children are typed (`sequence_overlap`, every child a read position), worded "operand" or
   "element". A record is a constructor call. A condition and its branch are no sequence. A
   `StringLit`'s placeholders and a `for` range's bounds are sequences too ("placeholder",
   "bound"). Placeholders were ruled a sequence by #117 (rev 303, FL-25); E0007 is unchanged.
   Accepting cases in `check/0023` and `check/0060` that now held such a shape bind the change
   with `let` first, as the spec's fix says; `check/1156` and `check/1158` were split into
   statements so they keep pinning E0501 and E0503.
8. **FL-23 → ruled (#116, rev 302).** A give-away without `take` (FL-14's: a constructor's or
   tuple's argument, a `let` of one name) of a place holding a resource is a change site
   (`implicit_give`, recorded after the constructor call itself is judged, so its own arguments
   stay E0501's). `lend_h(h, b: Holder(h).done())` is E0410; the swapped order is one E0410, no
   E0501.
9. **FL-24 A computed or local callee** (`adder(mut c)(c.n)`, `k(reset(mut k))`) is position 0
   of its call, as a receiver is ("the callee"); a function's name is not a position.
10. **Review fixes (#113 round).** An operator chain reports once per root (a root a part has
   its E0410 for is not judged again in the sequences above it; other roots are). Each root looks only at the positions that change or
   name it, found through the change and name indexes by span, with pairs past the best later
   position pruned: a 6,000-element list is linear (unit
   `wide_sequences_with_nested_changes_check_without_quadratic_cost`). The message names the
   changing part ("the receiver", "the callee") and the assignment fix names the sequence.
   `&&`/`||` operands are a sequence (FL-22). FL-25 → ruled (#117, rev 303): placeholders are a
   sequence, as built.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0064-std-math-bytes-list` | accepts | `math.atan2(y, x: x)`, `hypot`, `gcd`, `lcm` labeled |
| `check/1166-std-closed-modules` | rejects | `math.atan2(1.0, 2.0)`, `math.hypot(1.0, 2.0)`, `math.gcd(4, 6)`, `math.lcm(4, 6)` (E0200, unlabeled), `math.atan2(y: 1.0, x: 2.0)` (E0200); `typed` keeps its `Int`/`Float` pin as `math.gcd(x, b: 2)` |
| `check/0065-nested-mut-reads` | accepts | FL-18 nested reads, other roots, closures that do not change; `xs.push(xs.len())`; `both(take h, b: peek_handle(h))` (FL-15); reads beside a nested change of *another* root; a read inside the changing argument; a read in a condition beside a change in its branch (FL-22); a lone give-away without `take` and plain values copied into a constructor or tuple (`give_alone`, `copied`, #116) |
| unit `std_signatures_keep_the_parameter_rules` | rejects | E0310/E0311 over every std signature (#110) |
| unit `a_call_chain_with_nested_changes_checks_without_quadratic_cost` | accepts | an 8,000-level receiver chain with a nested `mut` per level |
| `check/1167-nested-mut-overlap` | rejects | the five spec examples; `outer_read` and `lent_then_given` moved here; nested read and capture (FL-20); report at the later position (FL-17); one per call with several conflicts; `set(mut c, plus(c, bump(mut c)))` one E0410; `pair(give(take h), b: h)` and `g(give(take h), give(take h))` one E0410, no E0501; each change kind beside a read (assignment, `mut self` receiver, std `xs.pop()`, `take self`); FL-20 closure in both width orders; a lent resource (no E0503); three positions (one E0410, no E0501); a record constructor; `self` in a closure (E0420 only); `c + bump(mut c)` with `impl Add`, `c.n + bump(mut c)`, `twice(bump(mut c) + c.n)` (one E0410, none from the call), list and tuple elements, chained operands, placeholders, range bounds, a computed callee (#113, FL-24); a resource given away into a constructor, a tuple or a `let` beside a read, both orders (#116: `into_constructor`, `into_constructor_first`, `into_tuple`, `into_let`, `via_branch_tail`); after review, two roots in one chain (two E0410s), a three-operand chain (one E0410), a local callee, a resource field (`field_given`), `&&`, an assignment in an operand. The file is re-blessed and each moved span read by hand |
| `check/1156-used-after-take` | rejects | `ctor_twice`, `tuple_twice`: a top-level give-away twice stays E0501 (#116) |
| `test/0003-more-forms` | runs | `read_argument_is_read_first` removed (now E0410; pinned in `check/1167`); `operands_run_left_to_right`, added for FL-22, went again when #113 made it E0410 |

## Review

- spec-reviewer (design, f0522ed): fix-then-ship — 6 MAJOR fixed (IN-14 keeps the observable cases and #113 asks; FL-22 operators, tuples and f-strings recorded and pinned; one rejecting case per change kind; accepting pins beside the rule; FL-4 and FL-18 amended; std E0310/E0311 unit test), MINORs fixed (closure width orders, all four unlabeled calls, lent case, assignment wording, operand order run-time pin) or recorded (an E0501 of its own cause beside a nested give-away shows after the fix, FL-17); explain text has no pin anywhere in the suite and gets none here
- spec-reviewer (review, 2573196): fix-then-ship — 2 MAJOR fixed (a third position's E0501 quieted, `three_uses`/`three_gives`; implicit give-aways recorded as FL-23, pinned, added to #113), 2 MINOR fixed (constructor case, message text in the note)
- rust-reviewer (review, 2573196): fix-then-ship — 2 MAJOR fixed (reported sites leave the index instead of being filtered, same-variable 16,000-level chain no longer quadratic; perf test covers that chain and a two-argument nest, no wall clock), MINORs fixed (roots deduplicated by a set, "used" for a bare name, doc comment, one root-node helper, `has_receiver` passed in, `changer` field, `self`-in-closure pinned)
- spec-reviewer (review round 2, 5bc97dc): ship
- rust-reviewer (review round 2, 5bc97dc): fix-then-ship — 1 MAJOR fixed (quieted uses kept as merged spans per root, not names: the same-variable chain no longer rescans earlier names), 1 MAJOR deferred (the perf test cannot catch a quadratic regression while the checker's own chain cost is superlinear: #114)
- spec-reviewer (review of the #113 fold-in, 45c8e2a): fix-then-ship — 3 MAJOR fixed (f-literal placeholders and `for` range bounds made sequences; a computed callee made position 0, FL-24), each pinned accepting and rejecting
- spec-reviewer (review of #113 on main, d755f95): fix-then-ship — 4 MAJOR fixed in 9f10416 (local callee is position 0, FL-24; `&&`/`||` and the non-sequences recorded, FL-22; E0007 premise asked as #117, FL-25; FL-18 amended), 1 MINOR fixed (wording)
- rust-reviewer (review of #113 on main, d755f95): fix-then-ship — 2 MAJOR fixed in 9f10416 (operator chains report once; wide sequences no longer quadratic), MINORs fixed (paren callee, wording, `Seq::first`)
- spec-reviewer (round 2 with #116, 9f10416): fix-then-ship — 2 MAJOR fixed (an `if`/`match` value's arms give their place away, `via_branch_tail`; chains skip only the root already reported, `two_roots_chain`)
- rust-reviewer (round 2 with #116, 9f10416): ship — MINORs fixed (duplicate `paren_callee` replaced by `field_given`, doc comment); a call reporting again beside an argument's E0410 deferred (#118)
