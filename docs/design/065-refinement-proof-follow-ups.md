# 065: Refinement proof follow-ups

**Implements:** DOC-SPEC 3 (`TypeDef = … | Type Refine`), 4 (subtyping, constants, `T.min_value`),
5 (constants, E0260), 12 (refinements, interval rules; rev 480). **Issues:** #284 (IV-19),
#285 (IV-18), #124 (SR-G), #147 (TL-11); #278 (IV-8) left open. **Status:** built

## Scope

- **#284, blame.** Each level of a refinement chain is judged on its own declared range, met
  with whatever of its base's range is known. With `type Lo = Int in Hi..9` and
  `type Hi = Lo in 1..5`, `let g: Hi = 3` proves `Hi`'s `1..=4`, then fails at `Lo`, and the
  message names `Lo`. Today `refined_range(Hi)` fails because `Lo` fails, so `Hi` is blamed.
- **#284, cascade.** A declaration whose bound already has an error (E0199 on `Other` in
  `type Rec = Int in 0..Other`, or SR-G2's E0200 and E0201) is bad: no value at a type whose
  chain holds it is judged. Its error is the root cause.
- **SR-G2 (from the design review).** A bound is a value of the base type. A literal of another
  type is E0200, and one outside the root's values or the base refinement's range is E0201, both
  at the bound. So `Pct in 200..=300`, an empty meet, is reported at its declaration (an E0201 at each bound), never at its uses. Bounds that hold no value between them (`5..=3`) are one E0201 at the range; a constant bound of another type is E0200.
- **#284, helpers.** One `root_range(t)` for a type's root integer range, used by `type_range`,
  `judge` and `divisors`. `covered` indexes the walk's diagnostics once, sorted by start, and
  keeps the E0700s it adds in a second sorted set.
- **#285.** `Int.min_value`, `Int.max_value` and the other integer types' are points. The
  type pass already records them in `facts.int_consts` (decision SB-2); the prover reads that map,
  not the member's text. A record field named `max_value` keeps its type's range, and
  `Natural.max_value` stays E0199 (`check/1403`).
- **#124.** A refinement whose base is a refinement is legal: the grammar's `Type Refine` takes
  any type, DOC-SPEC 4 makes a refinement a subtype of its base, and IV-14 (rev 475, 478) rules
  on refinements of refinements. The checker already proves a value against every level
  (design 058). What is missing is `R.of` at run time: `lower::refinement` matches the base
  *name* against the primitive list, so `Percent`, `Byte`, `Natural` and `other.Pct` as bases
  give "not built". Lowering now resolves the base type through `Env`, finds the root's kind
  (`Int`, `Float`, `len`), and meets the level's own literal bounds with its base's check. One
  `ir::Refine` still describes the whole chain, so the interpreter does not change. `R.of` keeps
  taking a value of the immediate base, not the root: another module's `pub opaque` base must
  not be skipped, so an `Int` goes through `Pct.of` before `Small.of`.
- **#147.** A bound may name a constant: the grammar's `Range = [Expr] .. [Expr]` allows it and
  nothing forbids it. E0260 gets the edge it lacked. Each refinement declaration becomes a node of
  the graph (not a constant), with an edge to each module constant its bounds name and to its base
  refinement's node. The bound's edges follow what an initializer's would: a constant, a call, an
  imported module's constant (`limits.cap`) and an `impl` constant (`Gate.most`). Each `R.of`,
  called or taken as a value, gives the body that holds it an edge to `R`'s node: a call
  directly, a value through the function-value hub (decision TL-6). `R.of` with such a bound
  still does not run, and nothing is proved through it: #305.
- **Left open.** #278 (`matching` literals and `R.of`): no code exists for a pattern that the
  subset rejects (a backreference, lookaround, a parse error), and building `R.of` needs an
  `ir::Refine` variant, so an arm in `agl-interp` (DF-15's crate). The issue has a comment, and
  ruling #306 asked for the code: E0702 (DOC-SPEC rev 486), built with #278 in #311. A refinement base cycle (`type A = B in …`, `type B = A in …`)
  passes `agl check` today and is outside these issues: #304. The refinement nodes of such a cycle
  hold no constant, so they emit no E0260, and lowering's recursion stops at `MAX_DEPTH`.

## Design

- `interval.rs`:
  - `Walk::refined_range(t)` meets a level's own bounds with its base's range when that is known,
    and with the root primitive's range when it is not. It still returns `None` for a level whose
    own bound is not a literal.
  - `Prover::level(t)` returns `Level::Unknown` for a level that `Env::bad_bound` names.
  - `compute` gains `FieldExpr => facts.int_consts`.
  - `root_range(&Ty) -> Option<Iv>` replaces the three inline copies.
  - `covered` reads a `BTreeSet<(start, end)>` of qualifying spans, built from `w.out` once in
    `sites`, and inserts each E0700 it pushes.
- `types/refine_decl.rs` runs in `lib.rs` after the scope pass has run for every unit and before
  the type pass. It checks each refinement's literal bounds (SR-G2) and returns
  `Env::bad_bounds: HashSet<(unit, decl)>`: each declaration whose `Range` holds an error, its own
  or the scope pass's. Every one is known before any type walk starts, so no file order can hide
  one (`check/1430`'s `zz.agl`).
- `lower::refinement(env, unit, decl) -> Option<ir::Refine>`:
  - It lowers the base type in the declaration's scope, and takes `env.root` for the kind.
  - It reads the level's literal bounds.
  - When the base is itself a refinement, it takes the base's check (a package refinement
    recursively, depth-capped; `codec::prelude_refine`; `std.refinement_check`) and meets the two.
    A different kind, or a base with no check, gives `None`, which is still "not built". So does a
    chain deeper than `MAX_DEPTH` (128), which no package is expected to reach.
  - The `Float` meet keeps the tighter high bound with its own `..=` or `..`. When the two are
    equal, `..` wins.
- `types/consts.rs`:
  - `collect` adds one non-constant node for each refinement `TypeDecl`.
  - `edges` adds the node's bound constants: each `NameExpr` in the `Range` that resolves through
    the module's item table to a constant. It adds the base refinement's node, through
    `env.refinement_base` and `type_decl`.
  - `Reach` gains `Refine { unit, decl, taken }`. `refinement_of` records the site, and
    `taken_functions` sets `taken`, as it does for functions.

## Errors and recovery

- E0700 still falls once per leaf, now at the level that owns the bound.
- E0260 for `let cap: Int = mk(3)`, where `mk` calls `Capped.of`, falls once, at `cap`, and the
  path names `mk` and `Capped`.
- `let cap: Capped = 5` gets IV-9's E0700 only. A declared type evaluates nothing (design 058
  removed the run-time check), so there is no edge, and E0260 does not double the report.
- A bound with an error gets no E0700. The constant evaluator never runs, because the package is
  not clean.

## Spec gaps

| Id | Question | Reading |
| --- | --- | --- |
| SR-G | A refinement whose base is a refinement | Legal. A value is proved against every level. `R.of` takes the immediate base and checks the meet of the levels, which must all be the same kind |
| SR-G2 | A bound outside its base, or of another type | A bound is a value of the base: E0200 for another type, E0201 outside the base. The declaration is then bad (IV-19) |
| SR-G3 | A cycle of refinement bases | Interim: accepted, no E0260, no panic (#304) |
| TL-11 | A constant named in a bound | Legal. Each `R.of` reaches what the bounds of every level read or call (E0260). A declared type does not, because it evaluates nothing |
| IV-18 | `T.min_value`, `T.max_value` | Points, per DOC-SPEC 12's `let` row: the value is known |
| IV-19 | Blame, and an erroneous bound | The level that owns the bound. A bound with an error proves and reports nothing |

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0180-refinement-chains` | accepts | IV-18 (`Int.min_value` in `%` and narrowing, `Int8.max_value`, a field named `max_value`); SR-G (bases `Byte`, `Positive`, a package refinement, another module's); SR-G2 (an open end, an exclusive end one past the base, the `Float` `..=`/`..` meet); a constant in a bound with no cycle |
| `check/0181-refinement-base-cycle-interim` | accepts (interim) | SR-G3 (#304) |
| `check/1430-refinement-chain-blame` | rejects | IV-19 (E0700 names `Lo`; nothing under `Rec`'s E0199, even from a file checked later); IV-18 (`Int.min_value` at `Natural`, E0710 at `Int.max_value.min(0)`); SR-G2 (E0200 for a `String`, `Float` and `Int` bound, E0201 at `Int8`, at `Pct`, an empty meet, a negative `len`); IV-9 (`Pct len`, `Int8.max_value` in a bound); SR-G (`Small.of` of an `Int`) |
| `check/1431-refinement-bound-cycle` | rejects | TL-11: E0260 through `Capped.of` called, `Limited.of` taken as a value, a base's bound, a call in a bound and an `impl` constant in a bound; none for `let fixed: Fixed = 5` |
| `test/0055-refinement-of-refinement` | runs | `R.of` on chains: `Int`, `Byte`, `Positive`, another module's base, an open end, `Float` `..` and `..=`, `len` |
| `check/1370`, `test/0041` | unchanged | Their outputs do not move |

## Review

- rust-reviewer (round 2, eb044d1): ship — pre-existing vacuous proof of an overflowing expression deferred (#318)
- spec-reviewer (round 2, eb044d1): fix-then-ship — 2 MAJOR (a value computed from a bad-typed one, and E0710 on one, still cascade) deferred to #319 after the last round
- spec-reviewer (review, 5a89a36): fix-then-ship — 7 MAJOR fixed in the fix pass (`len` on a number is IV-9, an empty range is E0201, an exclusive end judged by its last value everywhere, a value of a bad type not judged, a constant bound typed, opaque-base cases, and IV-20's negated literal, pre-existing); MINORs fixed (messages name the bound as written, E0010 alone excluded, the unpinned `limits.cap` edge dropped)
- rust-reviewer (review, 5a89a36): fix-then-ship — 2 MAJOR fixed (E0010 no longer hides a bound's E0201; a literal past `u64` is E0201); MINORs fixed (shared `range_ends` and `refine_base`, the code returned by name, sorted error spans, more cases); the depth cap is noted in Design
- spec-reviewer (design, 255beaa): fix-then-ship — 8 MAJOR fixed before code (SR-G2 E0200/E0201, the bound pre-pass, edges for calls and `impl` constants, `R.of`'s parameter recorded, the Float meet text, the base cycle, the missing cases, #305 for `R.of` with a constant bound); 3 MINOR recorded (IV-9's std constant in a bound, `json.decode` in #305, RC-2 and IV-9 rows)
