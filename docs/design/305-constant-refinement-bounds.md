# 305: Refinement bounds that name a constant, and two E0700 follow-ups

**Implements:** DOC-SPEC 12 (Refinements, E0700, E0201), DOC-SPEC 5 (E0260), DOC-SPEC 13
(`decode` checks the refinement), DOC-SPEC 14 (`.of`). **Issues:** #305 (TL-11b), #379
(OP-R2c), #388 (IV-9b). **Status:** built

## Scope

1. **#305.** A refinement bound that names a constant whose initializer is a literal is read as
   that literal everywhere a bound is read: the declaration checks (E0201), the interval proofs
   (E0700, IV-19c widening included) and lowering (`R.of`, `json.decode`). `let cap: Int = 100`,
   `type Capped = Int in 0..=cap`: `50` is proved, `200` is E0700 naming `0..=100`, and
   `Capped.of(n)` runs under `agl run` and `agl test`. `json.decode<T>` gets the E0260 edge TL-11
   gives `R.of` for each package refinement `T` holds.
2. **#379.** A generic call whose bound use was excused because the refinement's operator `impl`
   was set aside (E0231, OP-R2b), and whose return type is that excused parameter, gives no E0700
   at the refinement, whether read directly or through a `let`.
3. **#388.** In a refinement chain where a level below has no check (IV-9, RC-2), E0700 names
   that level, not the outer type, as IV-19 does for integer chains.

Left out (`deferred` issue #406, TL-11c): a constant whose initializer is computed (`50 + 50`, a
call, `Int8.max_value`), a module-qualified constant (`config.cap`) and a bound that calls a
function. These stay IV-9: no range, E0700, `R.of` not built. DOC-SPEC 12 gives a `let` name the
interval of its initializer, so this is narrower than the spec; TL-11c tracks the rest.

## Design

**Folding a bound (`lower/mod.rs`).** One function, `bound_value(env, unit, ast, n, depth) ->
Option<Num>`, reads a refinement bound:

- a literal, negated literal or parenthesised one: its value, as `number()` gives today;
- a `NameExpr` that resolves (`env.table(module).lower`, as `consts.rs` `refine_edges` does) to a
  package constant (`let` at module level, a `ConstDecl` node), or a `FieldExpr` `Type.name` that
  `bound_path` resolves to an `impl` constant: `bound_value` of its initializer
  (`body::const_value`), read in the constant's own unit and module;
- anything else, or depth past `types::MAX_DEPTH` (`let a: Int = b; let b: Int = a`, E0260's):
  `None`.

The constant's declared type is not consulted: a bound whose type does not fit its base is E0200
at the declaration (`bad_bounds`), and `judge` skips such a level.

Every reader of a bound goes through it:

- `refine_decl.rs` `bounds()` (E0201: empty range, `len` below 0, a bound outside the base's
  range through `below = refinement_of_type(base)`): a folded bound is checked as a literal one
  is, so `lo..=hi` folding to `10..=5` is one E0201 at the declaration, not E0700 at each use.
- `own_refinement` (takes the env and unit; `std_refinement` passes none, std bounds being
  literals): `in`, `len` and `Float` bounds, so `R.of` and `decode` are built with plain numbers.
  `ir::Refine` and the interpreter do not change.
- `interval.rs` `refined_range` and `widened_range` (IV-19c): integer bounds, in place of
  `const_int`.

**E0260 for `decode`.** Where the type pass records `Reach::Refine` for `R.of`
(`infer.rs` ~2571), a call to `json.decode<T>` records `Reach::Refine { taken: false }` for each
package refinement reached through `T`'s fields, variants and type arguments (depth-capped).
`consts.rs` already turns that into the TL-11 edge, so a constant whose initializer decodes into a
type whose bound reads that constant is E0260, folded or not.

**#379 (`types/infer.rs`, bound-use loop).** Where `poisoned_use` excuses an E0240, and the
callee's declared return type is the bare excused parameter, the call's result is typed at the
poisoned refinement (the argument type `met` that holds the set-aside impl) rather than the root:
then a `let` takes that type too. If the call's type is fixed before bound uses are judged, the
fallback is a set of excused call nodes that `judge` skips, followed through `let` bindings the
prover already reads. A return type that does not mention the parameter (`fn count<T: Add>(a: T)
-> Int`) keeps E0700. The change touches no E0161/E0200/E0210 code.

**#388 (`interval.rs` `level`).** When a package refinement's whole check is `None` and its range
is not `in ..`, read its own check alone (`own_refinement` over its root, no meet with the base).
If that exists, the level is that check, and `judge` goes on to the base level, which is
`Unchecked` and is named. Otherwise the level is `Unchecked` as today. `R.of` at the outer type
stays not built (RC-2, IV-9): only the proof changes.

## Errors and recovery

- E0700: fewer at folded bounds; none at an excused generic result; the chain case names the
  level with no check. E0201: now at folded bounds too, and newly reachable when a base folds
  (`type Low = Capped in 0..=200`). E0260: at a `decode` cycle. No message text changes.
- Folding never panics: every step returns `Option`, depth is capped.
- One diagnostic per root cause: an E0201 level is a bad bound, so its uses get no E0700.

## Spec gaps

- **TL-11b.** A bound naming a constant whose initializer is a literal, directly or through other
  such constants or an `impl` constant, has that value, in every reader of the bound. Narrower than
  DOC-SPEC 12's `let` interval rule; TL-11c tracks computed initializers. Amends TL-11 ("nothing
  is proved through the bound") and IV-9 ("a bound that is not a literal") for these bounds.
- **TL-11c.** Computed, called, std, qualified and negated constants stay IV-9 (#406).
- **TL-11d (decode).** `json.decode<T>` reaches each package refinement in `T` for E0260, as
  `R.of` does (DOC-SPEC 5 reach, DOC-SPEC 13 "decode checks the refinement").
- **OP-R2c.** An excused generic call whose return type is the excused parameter is typed at the
  poisoned refinement: E0231 is the root cause. Amends OP-R2b's "deferred #379".
- **IV-9b.** E0700 in a chain names the level with no check, as IV-19 does for integer chains.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0048-refinement-constant-bounds` | accepts | TL-11b: `Int`, negated, chained, exclusive, `impl`, `Float`, `len` bounds and a meet proved |
| `check/1206-refinement-constant-bounds-not-proved` | rejects | TL-11b: E0700 with folded ranges for each form above; E0201 at folded empty and negative-`len` bounds and at a bound outside a folded base; IV-19c widening through a folded end; computed and cyclic constants keep IV-9 |
| `check/1209-decode-refinement-cycle` | rejects | E0260 through `json.decode` at a refinement whose bound reads the constant |
| `check/1207-refinement-chain-unchecked-level` | rejects | IV-9b: `M = Mid matching "a"`, `L = Mid len 1..=3` name `Mid` |
| `check/1208-generic-result-at-refinement` | rejects | OP-R2c controls: no set-aside impl (`gadd` on `Pct`), and a set-aside impl whose callee returns `Int` (`count`): E0700 stays |
| `check/1130-operator-impl-on-refinement` | accepts (edited) | OP-R2c: `summed` returns `Tag`, and `summed_let` through a `let`, no E0700 |
| `check/1370-refinement-not-proved` | rejects (edited) | IV-9 kept: `cap` becomes `5 + 5` |
| `check/1431-refinement-bound-cycle` | rejects (re-blessed) | TL-11b: `Fixed`'s literal `fixed` folds, its E0700 goes |
| `test/0059-refinement-constant-bounds` | accepts | TL-11b at run time: `.of` for `Int`, negated, exclusive, `impl`, `len`, `Float` bounds; `json.decode` |

## Review

- spec-reviewer (design, uncommitted draft): fix-then-ship — 8 MAJOR, 3 MINOR, all taken into this revision (E0201 reader, #379 rule narrowed and widened to `let`, decode edge kept, 1431 and rows amended, rejecting counterparts, widened_range, spec-gap wording, test coverage)
- spec-reviewer (review, 4f4f3373): fix-then-ship — 5 MAJOR fixed in 4f5cca16 (fold cascade, OP-R2c and TL-11b/d coverage), 1 MAJOR deferred (#409), 2 MINOR (one pinned, one deferred #410)
- rust-reviewer (review, 4f4f3373): fix-then-ship — 2 MAJOR, 3 MINOR fixed in 4f5cca16
- spec-reviewer (review round 2, 4f5cca16): ship
- rust-reviewer (review round 2, 4f5cca16): 1 BLOCKER (decode walk hang on polymorphic recursion) fixed in 8b10ad68
