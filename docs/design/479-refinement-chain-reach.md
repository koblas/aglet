# 479: refinement chains reach their root and their impls

**Implements:** DOC-SPEC 5 (interface path, E0199), DOC-SPEC 12 (refinement bases, 128-level cap). **Pitfalls:** none new. **Status:** built

## Scope

Three gaps left by design 456, all in how `agl-check` walks a refinement chain:

- **#479 (IV-22c).** `impl<T> Named for List<T>`, `type Few = List<Int> len 0..=3`, `w: Few`: `w.name()` checks clean but lowering fails ("a generic call whose type arguments are not known"). Same at two levels.
- **#480 (SB-1b).** `Named.name(w)` on a refinement is accepted where `w.name()` reaches the same impl. It must be E0199 with the safe fix, as on a record.
- **#496 (IV-22e).** A legal 128-level chain (`T0 = Int in …`, `T1..T127` each refining the last) stops one hop short of its root `Int`: `let x: T127 = 2000` gives no E0700, and root methods and root impls are not found from `T127`.

Out of scope: anything about chains past 128 levels (E0254, check/1298, unchanged).

## Design

**Chain length (#496).** A legal chain has at most 128 refinement levels plus its root: 129 types. Every chain walk must see all 129.
- `Env::levels` (types/env.rs) takes `MAX_DEPTH + 1` items, so it yields the root too. `impl_for`, `through_impl` and `iface_path_resource` then find an impl on the root of a 128-level chain, as they already do for shorter chains.
- `Env::meets_cycle`'s depth test becomes "`levels` gave `MAX_DEPTH + 1` items and the last still has a base" (129 refinements). Same answer as today on every chain, stated on the new count.
- `root_by`, `method_of`, `poisoned` (env.rs) and `lower/codec.rs` `underlying` loop `0..=MAX_DEPTH` (or walk `levels`), so 128 hops reach the root. A chain past the cap still answers `Unknown` / nothing.
- The builder greps every other `for _ in 0..MAX_DEPTH` / `0..crate::types::MAX_DEPTH` hop loop over `refinement_base` in `agl-check` (infer.rs ~2348; member.rs ~1383; lower/mod.rs refinement recursion ~515) and gives each the same bound. Preferred: one shared walk (`levels`) rather than another hand loop. A loop that walks something other than a refinement chain keeps its bound.

**Direct call into a generic base impl (#479).** Already fixed on `main` (most likely by #483, "find impls down a chain"): at `d9481abe`, `w.name()` on `Few` and `Fewer`, from a test body, through a `Fewer` parameter, and with the impl body calling a generic helper, all check and run. This slice only pins it with test/0070, which is green before any code change. If the builder finds a shape that still fails, the following applies. The direct method-call path lowers `w.name()` through `lower/body.rs` `func_of`, which takes the call's type arguments from `facts.targs` as the checker recorded them against `w`'s own type, so the impl's `T` is never bound. The interface-path and bound paths already bind the impl's parameters against the chain level whose impl matched (`mono::through_impl`: `fit(target, imp, &level, …)` over `env.levels(t)`). The direct path does the same: when the callee is an impl method and its type arguments are not all concrete, bind the impl's parameters against the matched level with `through_impl`'s binding (shared, not copied), then the method's own. Where the binding belongs (checker fact vs lowering) is the builder's call; the rule is one binding routine for all three paths.

**Interface path on a refinement (#480).** In `types/infer/member.rs` the E0199 check decides `closed = pkg(&r, self) || (tuple/unit && !prelude_name)`. `pkg` needs a package record, sum or newtype, so every refinement counts as open and the path is accepted. A refinement's root can only be `Int`, `Float`, `String`, `Bytes` or a `List` (DOC-SPEC 12), never a package type, so "closed when the root is closed" reads as "closed when the root is known". New third arm, for `r` a package refinement:
- its root (`Env::root`) is not `Unknown` (a cycle or a chain past the cap stays open: its E0254 is the report, check/1297, check/1298);
- the root does not implement a prelude interface that declares `member` (`Pretty.show(w)` on a `String` root stays accepted, since `w.show()` meets `String`'s `Show` too, STD-1; `Plus.add(w, 1)` on a `List` root is judged);
- the root does not list `member` itself, and no other level of the chain has an inherent member of that name (checked in the `Found::Iface` arm) (`Lenny.len(w)` stays accepted: whether `w.len()` should run `String.len` or the nearer level's `Lenny.len` is a ruling question, #503; until then the path is not called a second spelling).

With those, the existing match on `env.member(&r, …)` gives E0199 + fix for `Found::Iface` of the same interface (impl on any level, root included), and the forced form for `Found::Ambiguous` (check/0102) and `Found::Own` (a refinement's own `name`), unchanged. A primitive itself stays open, as IP-4 has it (STD-1): `Counted.count(i)` with `i: Int` is accepted while `Counted.count(s)` with `s: Small` is E0199. The asymmetry is deliberate: a package refinement's member set is its levels' package impls plus its root's listing, all known once the prelude names are set aside; a bare primitive's is not yet (STD-1).

## Errors and recovery

- E0199 now fires on `I.m(x)` where `x` is a refinement at any depth and `x.m()` reaches the same impl; one diagnostic per call, safe fix to `x.m(…)`. Existing cases that spell an unforced interface path on a refinement to test dispatch move to the short form or to a forced form (two interfaces declaring the member); none may gain a second diagnostic.
- E0700 now fires on an out-of-range literal at level 128 of a legal chain, as it does at level 127.
- No new codes. Nothing new can panic: all walks stay bounded by `MAX_DEPTH + 1`.

## Spec gaps

- **SB-1b.** DOC-SPEC 5 makes `I.m(x)` E0199 when `x.m()` reaches the same function. IP-4 limited the second-spelling check to closed package types, tuples and `()`. Reading: a package refinement with a known root is judged too, under the guards above, so `I.m(x)` and `x.m()` are not two spellings of one call (INV-8). Amends IP-4 and MB-2 (a new row, not an edit). A bare primitive stays open (STD-1). Pinned by check/1307 (rejecting) and check/0105 (accepting).
- **IV-22c.** A direct call into a generic impl of a level binds the impl's parameters against that level, as `I.m(x)` and bounds do (IV-22b). No spec text needed beyond DOC-SPEC 12 "accepted wherever its base type is expected". Pinned by test/0070.
- **IV-22e.** "At most 128 levels deep" counts refinements; the root is the 129th type and is reached. Pinned by check/1304 and test/0071.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| check/1304-refinement-chain-128-levels-range | rejects (E0700 at `T127`; same line at `T126` also E0700) | #496, IV-22e |
| check/1307-refinement-interface-path-unforced | rejects (E0199 + fix at one, two, three levels; impl on the refinement over `String` and `List<Int>`; impl on the root, `impl<T> Labeled for List<T>` from `Few` and `impl Counted for Int` from `Small`) | #480, SB-1b |
| check/0102-chained-refinement-interface-call | accepts (forced by E0220 ambiguity, kept) | SB-1b |
| check/0105-refinement-interface-path-forced | accepts (forced by the refinement's own `name`; prelude name `show`; root-listed `len`; `Counted.count(i)` on bare `Int`) | SB-1b, IP-4 |
| test/0070-refinement-direct-generic-impl | accepts and runs (`w.name()` into `impl<T> Named for List<T>` at one and two levels) | #479, IV-22c |
| test/0071-refinement-chain-128-levels | accepts and runs (128-level chain from `T127`: impl on `T0` and on the root `Int`, by member call and through a bound; root's `show`; `T127.of`. A codec round trip of `T127`, if a refinement has one, for `lower/codec.rs`) | #496, IV-22e |

## Deferred

- #503 (ruling): which member `w.m()` runs when the root lists it or another level has it inherent.
- #507: `forall` in `agl-interp` walks refinement codecs under a cap of 64.
- #509: `Tag.tag(w)` with a `Self` parameter and the impl on the refinement is a false E0240.
- #511: `Env::holds` stops at depth 32; a newtype over a 128-level chain loses its law generators. Its case would also pin the `lower/codec.rs` change.

## Review

- spec-reviewer (design): fix-then-ship — 4 MAJOR fixed in the note (prelude-name and root-listed guards, IP-4 asymmetry recorded and pinned, root-impl and forced cases added; root-listed ordering to ruling #503), 2 MINOR fixed
- spec-reviewer (review, 771d3d54): fix-then-ship — 4 MAJOR fixed in ea2284ec (narrower prelude guard, inherent-on-another-level guard, E0700 cascade via `quiet_receiver`, no-receiver case); 1 MINOR (decisions rows) fixed; 1 MINOR deferred (#509)
- rust-reviewer (review, 771d3d54): ship — 3 MINOR fixed in ea2284ec (codec pin deferred to #511)
- spec-reviewer (round 2, ea2284ec): fix-then-ship — 1 MAJOR (accepting `Tag.tag(s)` twin) fixed in check/0105
- rust-reviewer (round 2, ea2284ec): ship
