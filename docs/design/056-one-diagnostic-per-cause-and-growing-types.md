# 056: one diagnostic per cause, and E0251 on growing types

**Implements:** DOC-SPEC 4 ("Checked at the definition", rev 466), 5, 6; front-end contract (one
diagnostic per root cause). **Issues:** #53, #79, #118, #121, #178, #187, #256. **Status:** built

## Scope
Six duplicate-diagnostic fixes in `agl-check`'s type pass and one new check:

| Issue | Before | After | Where |
| --- | --- | --- | --- |
| #53 | `let u: Int = a + b` (`String`s): E0200 at `a`, E0200 at `a + b`, E0038 | E0038 and the E0200 at `a + b` (the f-literal fix leaves it) | `infer.rs` `string_left_operand` |
| #178 | `let n: Option<Io> = None`, `Some(None)` under `Option<Option<Io>>`: E0440 at the type and at `None` | at the type | `infer.rs` `synth`: a field-less constructor value runs `expected_second_class` on its resolved expectation |
| #79 | `apply(fn(k) { None })` under `fn(Int) -> Option<Io>`: twice | once | same; the closure body is handed its written result |
| #118 | `g(c.n + bump(mut c), b: bump(mut c))`: E0410 twice | twice, recorded as intended: binding the inner call leaves the outer overlap | no code change; FL-17, `check/1343` |
| #187 | `Reader.over(take 5)` then `r.read_line()`, `r.close()`: E0240 at each | at `over` | `infer.rs` `check_bound_uses`: a type built by a failing header call is remembered; the same bound on a receiver of that type is not reported |
| #121 | `f"{o}"` for `Option`, `Result`, `Seq`: accepted | E0240 with `string.debug` advice | `bounds.rs` |
| #256 | `type P<T> = { a: Option<P<List<T>>>, d: T }`: accepted (T-26) | E0251 at the field | `inst_cycle.rs` `check_types` |

## Design
`check_types` reuses `inst_cycle.rs`'s graph: one node per type parameter of a package type.
Each outermost type written in a declaration's fields, payloads, newtype or refinement base is
lowered in the declaration's scope; for every package type it names with argument `A` for
parameter `Q`, an edge runs from each parameter `A` holds to `Q`, growing when `A` is more than
that parameter. A growing edge inside a strongly connected set is one E0251 per set, at the
field of its first growing edge in unit and source order (`Graph::cycles`, shared with the
function check). It runs once per package after the function check.

## Errors and recovery
E0251 adds nothing downstream: the holds walk (T-26) still ends on uses of such a type, so its
uses keep their own E0250/E0253 where a field fails independently (`check/1272`,
`check/1348`). The interpreter's growing-type tests (`test/1007` `find_cause_in_a_type_that_does_not_close`,
`test/1009` `a_codec_that_does_not_close`) are removed: their programs no longer check. Lowering's DI-3 and JS-15 bounds stay as backstops that no checked program reaches now.

## Spec gaps
- **Seq `Show`** (SR-14): the spec gives `Seq` no `Show`; E0240 with `string.debug(s.to_list())`.
- **Calls beside a reported argument** (FL-17): kept as two reports (second-mistake test). A
  sequence still quiets a root a part reported (`sequence_overlap`); that asymmetry predates this slice.
- **A function recursing through a growing type** gets its own E0251 beside the type's: deferred (#265).
- **SL-D2**: the root value is approximated by its type and the failing bound: a later receiver
  of the very type a failing header call built, failing the same bound, shares that cause.

## Conformance plan
| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/1340-string-sum-bound-to-int` | rejects | TY-3, SQ-3 |
| `check/1341-none-under-written-capability-type` | rejects | FL-7 |
| `check/1342-closure-result-under-written-type` | rejects | FL-7 |
| `check/1343-call-beside-nested-overlap` | rejects | FL-17 |
| `check/1344-value-through-failing-impl-header` | rejects | SL-D2 |
| `check/1345-show-of-option-result-seq` | rejects | SR-14, GN-9 |
| `check/1346-growing-generic-type` | rejects | T-27 |
| `check/0115-recursive-generic-type` | accepts | T-27 |
| `check/1348-growing-generic-type-uses` (was `0114`) | rejects | T-26, T-27 |

## Review
- spec-reviewer (review, c43436d): fix-then-ship — BLOCKER (`s + 1` accepted) and 4 MAJOR fixed in the fix pass (#118 reverted to two reports, #53 keeps the value's E0200, SL-D2 keyed on the bound, nested `Some(None)`); 1 MAJOR deferred (#265); MINOR one-E0251-per-set kept as DI-3 does
- rust-reviewer (review, c43436d): fix-then-ship — 3 MAJOR fixed (`s + 1`, case 1340, `cycles` order made total and one report per span); MINORs: cases added to 1346, backstop noted, `failed` a `HashSet`; per-edge `show_ty` and `(s) + 1` left as is (documented)
- spec-reviewer (round 2, fad2e7c): fix-then-ship — round-1 findings closed; 1 BLOCKER added by the fix pass (`pick(io, None)` accepted) fixed: the `None` hook resolves its expectation only as an argument of a call whose expected type is written
