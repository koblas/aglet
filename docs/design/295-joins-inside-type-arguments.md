# 295: Joins inside type arguments

**Implements:** DOC-SPEC 4 (subtyping rules 1 and 3), 6 (inference), 12. **Pitfalls:** IMP-10. **Status:** built

## Scope

Decision RC-8 joins an `if`, a `match` or a list literal with no expected type at the top level
only: a refinement inside a type argument takes the first value's type, so
`[[fifty()], [big()]]` is `List<List<Pct>>` with E0700 at `big()` while the swapped order is
`List<List<Int>>`. This slice makes those joins pointwise and order-independent (#295 case 1),
and joins `Result`'s error slot by union at the top (DOC-SPEC 4 rule 3, IMP-10): at 978bd9b5,
`if c { r1() } else { r2() }` with `Result<Int, E1>` then `Result<Int, E1 | E2>` is E0200 at
`r2()`, while the swapped order is `Result<Int, E1 | E2>`.

Left to #454: #295 case 2, a type parameter held both bare and nested
(`apply<T>(x: T; f: fn(T) -> T, other: T)`, `spread<T>(p: P<T>, x: T)`). Settling `T` from the
bare arguments before typing a lambda that comes earlier in the source needs the checker to
type arguments out of source order; the walk is a single preorder pass (`infer.rs:471`) that types
each argument as it enters it. `deferred_paths` defers path calls after typing, not typing itself,
so it is no precedent. That case keeps RC-8b's behaviour (first argument fixes `T`).

## Design

All in `crates/agl-check/src/types/infer.rs`, or a new `infer/join.rs` if it passes ~200 lines.

**Positions and site values.** A position is a path of type-argument indices under the top
(`List<Option<_>>` has positions `[]`, `[0]` and `[0,0]`). An expression is a *site container*
when its tail (through blocks, parens, and the branches of a nested `if`/`match`) is:
- a list or tuple literal: its children fill positions `[0]` (each element) or `[i]`;
- a call, function or constructor (`Some`, `Ok`, `Err`, a generic type's constructor), whose
  result holds its own type parameter `T` at position `[i]`, under RC-8b's conditions: every
  parameter or field that mentions `T` holds it bare, `T` has no bound, and no type arguments
  are written. The arguments at `T` fill `[i]`. Otherwise the call is not a container: a
  lambda or a bound could produce a `T` no argument shows (`mk<T>(x: T; f: fn() -> T)`).

Anything else (a name, a field, any other call) is *fixed*: its type is its type at every
position under it. A position a container fills with nothing (`Ok(1)`'s error slot, `[]`'s
element) takes no part, and its variable is bound to the join's type there.

**1. The walk.** A later value is typed against the first value's type, with the top-level
refinement rooted (today's `join_expect`) and fresh variables (one set per later value) at:
- each position the first value fills down to a leaf expression, unless the leaf's type is a
  function type (a lambda's parameters still come from the first value). A literal leaf gets
  one too: `xs` after `[5]` fits `List<?a>`;
- the error argument of a top-level `Result`, whatever the first value is, so `r2()` after
  `r1()` is not held to `r1()`'s error type.

At a position the first value fixes, a later value meets the first's own type, as today:
`[big()]` after `xs` is E0700 at `big()`, `ys: List<Int>` after `xs: List<Pct>` is E0200.

**2. The join** (`join_of`, `narrow_join`) is `join_at(position, values)`, where each value is an
expression or a type fixed by an enclosing fixed value. In this order:
1. **Error argument.** At the error argument of a position whose values are `Result`s (each
   value an expression there: the top, or `Some(r1())` beside `Some(r2())`), the join is the
   union of every value's error members, fixed ones included (DOC-SPEC 4 rule 3 widens each
   value at its own top; IMP-10 flattens, deduplicates and sorts). `Err(e)` contributes `e`'s
   type; `Ok(1)` contributes nothing.
2. **A fixed type.** Some value is a fixed type: the first such is the position's type. Another
   fixed type that differs is E0200 at its value (no covariance), and the join is `Unknown`
   (#264). Each expression enters it by top-level subtyping (DOC-SPEC 4 rules 1 and 2):
   `Never` fits; a refinement leaf is pushed to `refine_sites`, so the interval pass proves it
   (`[5]`), reports E0700 (`[big()]`) or, for another module's opaque refinement, E0197.
   An expression at another module's opaque refinement whose base is the fixed type is the
   RC-12 mix with the base on the fixed side: E0197 at the fixed value (`ns` in `[[s], ns]`
   and `[ns, [s]]`), and the position keeps the fixed type.
3. **Containers.** No fixed type, and at least one expression is a container: recurse into each
   type-argument position. A container gives the children that fill it; any other expression
   gives its own type argument there as a fixed type. So `[[big()], xs]` meets `big()` and the
   fixed `Pct` at `[0]`: rule 2, E0700 at `big()`, in either order.
4. **Leaves.** No fixed type and no container: RC-8's top-level join of these expressions
   (today's `join_of` body): `Never` left out, the chain level every value lies in else the
   base, a literal widens, `join_opaque` with E0197 at base leaves (RC-12 at the position:
   `[[g], [s]]` is `Grade` with E0197 at `s`; `[[o], [s]]` is the base, silent).

So the fixing rule comes before the opaque rule: `if c { xs } else { ns }` with
`xs: List<score.Score>`, `ns: List<Int>` is E0200 in either order, as today. One diagnostic per
leaf span: a leaf already reported by an inner join (`[if c {[n]} else {[s]}, [s]]`) gets
nothing more from the outer one.

**Recorded types.** The join node is recorded at the join's type. A site container keeps its
own recorded type (`[fifty()]` is `List<Pct>` inside a `List<List<Int>>` join; a literal leaf entering a fixed refinement is unified into it, so `[5]` beside `xs: List<Pct>` is recorded as `List<Pct>`). That is a covariance inside `node_tys`, recorded in RC-8c:
its consumers (the interval prover, `reach`, `linear`, `old`) read leaves, calls and temporaries
at their own types, every leaf that enters a narrower position is pushed to `refine_sites`, and
no lowering takes checker types yet (RC-1). #459 tracks it for lowering.

## Errors and recovery

E0200 at the later fixed value whose type differs; the join is `Unknown`, so no later use
reports again. E0700 and E0197 through `refine_sites` and `join_opaque`, one per leaf, none
inside an E0200. No new codes.

## Spec gaps

- **RC-8c.** DOC-SPEC 4 has no join rule. Reading: a join recurses into type arguments through
  the values built at the join (list and tuple literals, calls holding an unbounded `T` bare
  with no written type arguments); a value not built there fixes every position under it, and
  the others enter it by subtyping at their own top; an opaque refinement entering its base fixed by another value is RC-12's E0197 at that value. A function type is one fixed leaf. A
  container node keeps its own recorded type (above). Keeps subtyping to its three places.
- **RC-8d.** A `Result`'s error argument joins by union wherever the `Result` values are the
  expressions at a position (top level, or `Some(r1())` beside `Some(r2())`); a fixed
  `Result` takes the others by member inclusion.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| check/0092-type-argument-joins | accepts | `[[fifty()],[big()]]` both orders `List<List<Int>>`; `[[fifty()],[fifty()]]` stays `List<List<Pct>>`; `if c {xs} else {[5]}` both orders `List<Pct>`; `[wrap(fifty()), [big()]]` both orders; `Some`, tuple positions; `[[todo],[5]]` both orders; a `match` join; `Result<Int,Lost>` with `Result<Int,Late\|Lost>`, `Result<Int,Late>` with `Result<Int,Lost>`, `[Some(r1()), Some(r2())]`, `Ok(1)` beside `r1()`, each both orders |
| check/1287-type-argument-join-mismatch | rejects | E0200 at the later of two fixed values (`xs`, `ys`) both orders; E0700 at `big()` beside `xs` both orders, as `if` and as `[[big()], xs]`; `[[fifty()],[5]]` both orders and `[[150],[big()]]` shown by `return`; a call that fixes its position (bounded `T`, `T` inside another parameter, written type arguments) with E0700 at the lambda's `500` or E0200; `Ok` slots that differ |
| check/1288-opaque-type-argument-join | rejects | E0197 at `n` in `[[s],[n]]` and `[[n],[s]]`, at `ns` in `[[s], ns]` and `[ns, [s]]`, `Some(s)`/`Some(n)` both orders, `[[g],[s]]` at `s`, nested `if` reported once; `[[o],[s]]` and `[[s],[s]]` silent; `xs: List<score.Score>` with `ns: List<Int>` E0200 both orders |
| check/1400 `inner_list`, 1401 `inner_lists` | updated | now joined; 1407 `not_joined` points at #454 |

Deferred: #454 (#295 case 2, a type parameter held bare and nested), #459 (recorded container
types for lowering), #471 (a first value that leaves a position open), #472 (diagnostic span
scans).

Built beyond the plan: RC-8b argument joins use the same join (check/0093); a later list, `if`
or `match` joins its own values before fitting the walk's type (`hold_join`); a value still open
at a position (`None`) takes no part there (check/0092 `open_value`); leaf mismatches pinned in
check/1289.

## Review

- spec-reviewer (design, cd2649e3): fix-then-ship — 1 BLOCKER (generic call as container), 6 MAJOR; fixed in 9f3c9c75
- spec-reviewer (design, 9f3c9c75): fix-then-ship — 4 MAJOR (top-level `Result` union in the walk, literal-first position, `[[s], ns]` against RC-12, mixed container and fixed position); fixed in the next commit
- spec-reviewer (review, f0957b72): fix-then-ship — 3 MAJOR fixed in 9b1567e3 (open `None`, shared walk variable, RC-8d record), 2 MINOR fixed
- rust-reviewer (review, f0957b72): fix-then-ship — 3 MAJOR fixed in 9b1567e3 (literal error members, nested `if`/`match` order, coverage), 2 MINOR fixed, 1 MINOR deferred (#472)
- spec-reviewer (review round 2, 9b1567e3): fix-then-ship — 1 MAJOR (RC-8c record) fixed in the squash; `None`-first order deferred (#471)
- rust-reviewer (review round 2, 9b1567e3): ship
