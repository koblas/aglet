# 304: refinement base cycles, overflow intervals and bad-bound taint

**Implements:** DOC-SPEC 12 (refinements, interval rules), DOC-SPEC 14 (codes). **Issues:** #304
(SR-G3), #318 (IV-21), #319 (IV-19b); ruling #346. **Status:** built

## Scope

Three follow-ups of design 065, all in the refinement prover and refinement declarations:

1. **#304, SR-G3.** A cycle of refinement bases (`type A = B in 0..=1`, `type B = A in 0..=1`,
   or `type A = A in 0..=1`) is reported once. It is E0254 `refinement-base-cycle`, ruled in #346 and written into DOC-SPEC rev 495.
2. **#318, IV-21.** An integer expression whose interval lies wholly outside its type
   (`100 + 100` at `Int8`, `-(-128)`) no longer gets an empty interval, which `Iv::within`
   accepted as proved.
3. **#319, IV-19b.** A value computed from a value whose type chain holds a bad level
   (`r + 1`, `r.min(5)` with `r: Rec`), and a divisor of such a type, report no E0700 or E0710.

Out of scope: chains deeper than `refined_range`'s cap of 8 (a separate issue if a case shows a
bug); narrowing facts taken from a tainted operand (see Spec gaps).

## Design

**Cycle detection** (`types/refine_decl.rs`, before `bounds()`). One node per package
refinement `TypeDecl` (unit, node); an edge to its base when `Env::refinement_base` gives a
package refinement (resolved through `Env::type_decl`). Each node has at most one edge, so
following edges from each node finds every cycle. The declaration that closes a cycle is the
member that comes last in unit order (files sorted by path) and source order: reading the
package in order, its base is the reference that completes the cycle. This choice does not
depend on where a search starts, so an unrelated declaration that leads into the cycle never
moves the diagnostic (CN-2's "innermost on the path the search meets" would). That member gets
one E0254 at its base type node, with every other member as a `related` span. A self-cycle is
a cycle of one. A declaration whose base chain leads into a cycle without being on it gets no
E0254.

- Every declaration on a cycle joins `bad_bounds`, so its uses report no E0700 or E0710, as
  DOC-SPEC 12 (rev 495) says. A declaration that only leads into a cycle (`type C = A in 0..=1`)
  joins it too: its chain has no root either, so no range is known for it. This extension is
  recorded as decision SR-G4.
- For members and lead-ins, `bounds()` runs only its checks that need no base: a range that
  holds no value (`5..=3`), a negative `len` bound, a literal too large for any integer type.
  The checks against the base (E0200 of another type, E0201 outside the base) are skipped: there
  is no root to judge against.
- New `Env` field `cyclic: HashSet<(usize, u32)>` (members only), filled with `bad_bounds` in
  `lib.rs`. `Env::root` returns `Ty::Unknown` at once when it reaches a member, instead of
  spinning to `MAX_DEPTH`. Lowering's `.of` sees `Unknown` and stops.
- The graph spans every unit of the package, so a cycle across files of a module is found like
  any other.

**Overflow** (`types/infer/interval.rs`). One helper, `fit(v, range, root)`: when `v` is not
empty and lies wholly outside `root`, the range of the node's root integer type, `v`
unchanged; otherwise `v.meet(range)` as today. It replaces the meet with the type's range at
the three places a result is met with its type: `iv` (line 376), `chain` (line 459) and
`binding` (line 576). Only the root range counts: an empty meet with a refinement level's
range means the value already failed that level upstream (`let y: S = 50` with
`S = Int in 0..=10`), and keeping `50` there would give a second E0700 at each read of `y`. The narrowing meets (`apply`, `narrow`, `arm_interval`)
stay: an empty interval there is dead code and stays proved. Judging on the unmet interval
everywhere was rejected: `fn inc(n: Natural) -> Natural { n + 1 }` would fail, its high end
being `i64::MAX + 1`. The meet stays because an overflowing operation traps; only a result
wholly outside its type keeps its mathematical interval, which DOC-SPEC 12 says it is computed
over. `hull` of an `if` with one overflowing branch then sees that branch.

**Taint** (`types/infer/interval.rs`). A node is tainted when its type's refinement chain holds
a bad level (the test `judge` already applies to the leaf), or when its interval is computed
from a tainted operand: through `chain` (either side), `call` for `min`/`max`/`abs`/`clamp` and
a conversion (receiver and arguments), parens, a block's tail, `if`/`match` branches, a negation,
a name whose immutable binding's initializer, or `match` scrutinee, is tainted, and a name
narrowed by a comparison with a tainted operand (`if n < r { n }`: with the bound fixed, the
fact may well prove `n`, so the bad bound is the cause). Taint is
kept beside the interval in its memos (`memo`, `bind_memo`, `arm_memo`), so a memo hit keeps it.
A call whose interval is its return type's (`f(r)` with `f -> Int`) is not tainted: the
subtree mentioning `r` is no reason. `judge` returns `None` for a tainted leaf; `divisors`
skips a tainted divisor.

## Errors and recovery

- **E0254** (new, DOC-SPEC rev 495): once per cycle, at the closing declaration's base type. No
  E0260, E0200, E0201, E0700 or E0710 follows from any member or any declaration that leads
  into one, at any use. No panic; `root` and `refined_range` end.
- **E0700** now reported for a value whose interval lies wholly outside its type, at a refined
  site. A site with no refinement (`fn f() -> Int8 { 100 + 100 }`) still reports nothing: the
  addition traps at run time.
- **E0710** now reported for a divisor whose mathematical interval is zero alone
  (`100 + 100 - 100 - 100` at `Int8`); suppressed for a tainted divisor.

## Spec gaps

- **SR-G3.** Settled by ruling #346, DOC-SPEC rev 495 (section 12): a chain of bases must end at
  a type that is not a refinement; a cycle is E0254, once per cycle at the declaration that
  closes it, and no use of a member reports E0700 or E0710. Which declaration closes it follows
  no search order: the member last in unit and source order (see Design).
- **IV-21.** DOC-SPEC 12 computes intervals over the mathematical integers and keeps an
  overflow check where a result does not fit. Reading: a result is met with its type's range
  (an overflowing operation traps), except when the two are disjoint, where it keeps its
  mathematical interval.
- **IV-19b.** A value computed from a value of a type with a bad bound is not judged (E0700),
  nor is a divisor of such a value (E0710): the bad bound is the root cause. A name narrowed by
  a comparison with a tainted operand (`if n < r`) is tainted too. Taint can hide a real error
  that no fix to the bound would cure (`r.min(5) + 1000` at `Pct`); that refinement is #353.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/1130-refinement-base-cycle` | rejects | E0254: a two-cycle with a lead-in declared before it, a self-cycle, a three-cycle with a member in a second file, a `len` two-cycle, a member whose bound would be E0201; uses (`fn f() -> A { 0 }`, `A.of(n)`, a divisor, a member at a `String` site) report nothing more than their own cause; a lead-in `5..=3` keeps its E0201 |
| `check/1131-overflowing-interval` | rejects | E0700 at `100 + 100` at `S = Int8 in 0..=10`, `-(-128)` at an `Int8` refinement, the same through a `let`, an overflowing `if` branch; E0710 at `100 + 100 - 100 - 100` at `Int8`; `let y: S = 50` read at a refined site gives exactly one E0700 |
| `check/1132-bad-bound-taint` | rejects | Only E0199 for `r + 1`, `r.min(5)`, `abs`, `clamp`, a conversion, negation, an `if` branch, parens, a a `match`-scrutinee binding, `n % r`, `100 / p`, a `let` of `r + 1` read at two sites, narrowing by `r` (E0700 and E0710); `fn h(r: Rec) -> Pct { widen(r) }` still E0700 |
| `check/0044-interval-fit` | accepts | `n + 1` at `Natural`; `100 + 100` at plain `Int8`; a narrowed dead branch still proved; a divisor `a + a - 100` through the meet |
| `check/0045-refinement-not-cyclic` | accepts | `type L = List<L> len 0..=2`; a chain several levels deep under the cap |
| `check/0046-fixed-bound-proves` | accepts | 1132's bodies with the bound fixed (`0..50`, `1..50`): each proved |

`check/0181-refinement-base-cycle-interim` is removed; 1130 replaces it. Decisions: new rows
SR-G3b (built, ruling #346), SR-G4 (lead-ins), IV-21 and IV-19b, appended; the old SR-G3 and IV-19 rows get a
"**Superseded by …**" lead, as RC-2 does, so no row points at the deleted case.

## Review

- spec-reviewer (design): fix-then-ship — 4 MAJOR fixed in the note (fit against the root range only; narrowing by a tainted operand taints; cases for every taint path, an accepting twin, E0710 through the meet, more E0254 shapes; lead-ins recorded as SR-G4 and base-independent E0201 kept), 2 MINOR fixed (closing member by package order, superseded decision rows), 1 MINOR deferred (#353)
- spec-reviewer (review, 5b19d132): fix-then-ship — 2 MAJOR fixed in 1b4c43a3 (taint lost at a cyclic or lead-in operand; a refined `let` met with `fit` reported twice), 1 MINOR deferred by widening #353
- rust-reviewer (review, 5b19d132): fix-then-ship — 2 MAJOR fixed in 1b4c43a3 (same taint loss; unpinned rootless E0201 checks), 2 MINOR fixed (shared `len_fault`, bad-chain memo)

## Departures from the plan

- E0254's related spans name only members in the closing member's file, since `Related` carries no file (as E0196 does). Members in other files are named with their file in the message.
- A literal too large for any integer type in a cyclic or lead-in `in` range is E0201 "this literal is not a value of any integer type" (SR-G4).
- `binding` uses `fit` only when the declared type is not a refinement; a refined binding takes the plain meet, so a value already judged against it is not reported again at each read.
- `check/1132` gives each bad bound its own unknown name: a bound reusing a name already reported in its file is not marked bad (#361).
