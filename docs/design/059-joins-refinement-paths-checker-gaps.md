# 059: Joins of a refinement and its base, refinement type paths, and five checker gaps

**Implements:** DOC-SPEC 3 (Visibility, rev 472), 4 (subtyping rule 1; "Checked at the
definition"), 5 (Take row), 10 (rule 6), 12 (refinements). **Issues:** #253 (RC-8), #264 (DD),
#244 (RC-3), #263 (SB-6), #270 (RC-11), #271 (MC-14), #265 (T-27b), #233 (PAT-N); #272 (RC-12)
is answered by DOC-SPEC rev 472, #280 (SB-6) and #281 (RC-12b) by rev 475. **Status:** built

## Scope

- **Joins (#253, #272).** The value of an `if`, a `match` and a list literal with no expected
  type is the *join* of its branches, arms or elements, not the first one's type. Left out after
  the design review: a generic call's arguments and a join inside a type argument (#279).
- **Mismatched joins (#264).** A join one of whose values got its E0200 against the first is
  `Unknown` (a list: `List<Unknown>`), so later uses add nothing.
- **Type arguments (#244).** A list or tuple literal written where its type is expected takes
  that type when each element fits its slot: `[5]` at `List<Pct>`, `(5, 1)` at `(Pct, Int)`.
- **Refinement type paths (#263).** `R.member` where `R` is a refinement reaches `R.of` and the
  associated items of `R`'s own `impl`s; anything else is E0199, with the base's spelling as
  advice when the base has the member (`Natural.parse` → "write `Int.parse`").
- **#270.** A `mut self` method called on a place whose type is another module's `pub opaque`
  refinement, when the method's receiver type is wider (a `List` method on a length
  refinement of `List`), is E0197.
- **#271.** E0502 for a type parameter passed on (`give(take x)`, `x: T`): a bare `T` whose
  function's signature holds it outside every resource type's arguments is never a resource
  there (DOC-SPEC 10 rule 6). Left out: an untyped `take x` of a lambda with no expected type,
  whose parameter DOC-SPEC 5 gives no type source; #271 stays open for it.
- **#265.** A generic call gives no edge to a type parameter that the callee's signature holds
  only inside a type that `check_types` reported as growing.
- **#233.** A prelude primitive (`Int32`, `Bool`, `String`, …) used as a pattern constructor
  says it has no constructor, instead of "not a prelude name".

Left out: interval proofs and E0700 (DF-11, #241) — this slice changes which value reaches a
refinement, not how it is proved.

## Design

**The join** (`types/infer.rs`: `join_expect`, `join_of`, `narrow_join`, `join_opaque`). For
an `if`, `match` or list with no expected type, later values are typed against the first one's
*base* (`join_expect`) and recorded in `join_kids`. When the frame closes, `join_of`:

1. leaves out `Never` and `Unknown` values;
2. returns `Unknown` when a later value has its E0200 at its tail expression or does not fit the
   first's base (#264). An unrelated error inside a branch leaves the join typed;
3. when a value lies in another module's `pub opaque` refinement `O` (the most refined one) and
   every such value's opaque level is on `O`'s chain, returns `O` and reports E0197 at the tail expression of every value
   not in `O`, in either order, a literal included with its literal message (DOC-SPEC 3, rev
   472). Values are typed against the base, so VA-8 adds no second E0197;
4. otherwise returns the first level of the first value's refinement chain that every value
   lies in, else the base. A literal lies in none, so it widens: `[fifty(), 5]` and
   `[5, fifty()]` are `List<Int>`; an outer expected type gives each element its type instead.

A later value that is itself an `if` or `match` (`else if`, an `if` as an arm) is typed against
the base, which it would return as its type; `narrow_join` returns the narrower join instead
(and runs step 3), so nesting does not change the outer join.

**Literal operands (rev 472).** A comparison's right operand expects the left's root; `+` and
`%` check the right against the left's root. A literal operand at another module's opaque
refinement is then legal (`s > 50`, `s + 1`), and `x = x + 1` reports one E0197 at `x + 1`, the
`Int` that enters `Score`. VA-8 holds for a literal anywhere else.

**#244.** `ListExpr` and `TupleExpr` with an expected type of the same shape whose every element
fit (each was checked against its slot, recording its refine site) take the expected type.

**#263.** `type_member` for a package refinement, and the prelude refinement path for `Natural`,
`Positive`, `Byte`: after `.of` and own `impl` items, E0199 "type `R` has no associated
function or constant `m`"; when the base type path has `m`, the message adds "write
`Base.m`" (no fix: the result type differs). Value lookups keep using `closed()` unchanged.

**#270.** At each `mut self` method call, `(receiver, receiver type of the method)` joins
`mut_arg_params`; `opaque_mut_args` reports it with a receiver message.

**#265.** `check_types` runs first and returns the package type declarations in its growing
sets; `check` gives no edge to a type parameter that the callee's signature holds only inside
one of them, so `spread<T>(p: P<T>, x: T)` still grows through `x`.

## Errors and recovery

E0197 at a join's base value: the join is the opaque type, so `keep(v)` adds nothing. A
mismatched join is `Unknown`. A join's base value enters no refinement, so its run-time check
moves to where the join enters one.

## Spec gaps

- **RC-8 (join of a refinement and its base).** Least upper bound along the refinement chain;
  literals widen; order-independent for `if`, `match` and lists. Generic arguments and joins
  inside type arguments deferred (#279).
- **RC-12 (two opaque refinements in one join).** One that refines the other: the more refined
  one wins. Siblings: the join is their common level with no report, and E0197 falls at a later
  use (#281, ruled (b) in rev 475).
- **RC-12.** Ruled by DOC-SPEC rev 472 (option (c)): VA-8, RC-10, RC-12 rows updated.
- **SB-6 (what `Natural.parse` reaches).** Silent. Chosen: only `.of` and the refinement's own
  items; the base's associated items are not reached (`Natural.parse` would return
  `Option<Int>`, not a `Natural`). Ruled (a) in rev 475 (#280).
- **RC-3.** A literal list or tuple takes its expected type; each element keeps its refine site.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0160-refinement-joins` | accepts | joins with no E0197; `[fifty(), fifty()]` keeps `Pct`; `[5]` at `List<Pct>`; `s > 50`, `s + 1` at an opaque type; `Natural.of`, own impl items |
| `check/1400-refinement-join-types` | rejects | join types through E0200 messages (`List<Int>` both orders, if, match, generic call, `[fifty(), 5]`) |
| `check/1401-opaque-join-base-first` | rejects | E0197 at the base value in either order (if, match, list) |
| `check/1402-mismatched-join` | rejects | one E0200 for a mismatched if, match, list |
| `check/1403-refinement-type-path` | rejects | `Natural.nope`, `Natural.parse`, `Pct.nope`, `Pct.max_value` E0199 |
| `check/1404-opaque-mut-self` | rejects | E0197 for `push` through an opaque length refinement, a field too |
| `check/1405-refinement-type-args` | rejects | a literal list at an opaque type argument (VA-8), a tuple element that misses its slot |
| `check/0132-take-resource` | accepts | a resource `impl` parameter passed on with `take` (#271) |
| `check/1305`, `1346`, `1263`, `1048`, `1306`, `1072` | updated | #271, #265 (and `spread`), #233, #264, rev 472 |
| `test/0041` | updated | the join's value is checked where it enters a refinement (`test/1023` left with design 058) |

## Review

- spec-reviewer (design, 84e42e1): fix-then-ship — 9 MAJOR: nested joins (narrow_join), literal first (step 4), two opaque refinements (RC-12 choice), mismatch before E0197, missing cases (1405, 0132, 0160 additions), #265 per edge; generic-call joins, joins inside type arguments (#279) and #271's untyped lambda (left open) taken out of scope; SB-6's Byte.max_value put in ruling #280.
- spec-reviewer (review, 3aab67d): fix-then-ship — 3 MAJOR fixed: a nested join with an E0200 is `Unknown` (no second E0197), an outer join's E0197 goes to each base value of a nested join (`join_leaves`), a list's `Never` first element is left out; MINOR: #279 text corrected and `[[s], [n]]` pinned, sibling opaque refinements put in ruling #281.
- rust-reviewer (review, 3aab67d): ship — MINOR fixed: the E0200 scan in `join_of` runs only after a failed fit, `outside_grown` uses `binary_search`, `sibling_expect` inlined; MINOR deferred: coverage of rarely reached branches (#282).
- Rulings (rev 475): SB-6 kept as built; RC-12b reworked to (b), sibling opaque refinements join to the base. Rebased onto #287 (E0700): a `mut self` receiver reports E0197 or E0700, never both.
