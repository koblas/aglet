# 543: `Self` settled over all arguments; path advice on refinement and generic levels

**Implements:** DOC-SPEC 4 (subtyping), 5 (method lookup, interface paths), 6 (type arguments),
12 (refinements and interfaces), 14 (safe fixes). **Issues:** #543 (IV-22n, ruled), #542 (SB-6c),
#539 (IV-22m). **Builds on:** design 521, design 544 (`Env::level_at`, `infer/join.rs`).
**Status:** built

## Scope

1. **#543, IV-22n (ruled 2026-12-08 on #543).** An interface path with no receiver settles `Self`
   over all its `Self` positions before judging any. Today the first one settles it, so
   `Mix.mix(w, ys)` is a false `type-value-mismatch` while `Xim.xim(ys, w)` is accepted.
2. **#542, SB-6c.** `LongWord.m(w)` where `impl Word { fn m(self) }` and `impl M for LongWord
   { fn m(self) }`: `call-method-receiver-missing` says "call it on its receiver, `x.m(…)`", but
   `w.m()` runs `Word`'s inherent `m` (DOC-SPEC 5). It must name `M.m(w)` and fix to it.
3. **#539 item 1, IV-22m.** A safe fix for a refinement's type path to a generic deeper level
   (`Two.tag(w)`, `impl<T> Tag for Few<T>`, `type Two<T> = Few<T> len 2..=2`). Ruled IP-6 says a
   type path naming a generic type without its arguments does not reach its interface impl, so
   `Few.tag(w)` is not a call that checks (probed: `name-member-unknown`), and `Tag.tag(w)` is
   the one spelling (accepted). So the safe fix is the **interface path**: `Two.tag(w)` →
   `Tag.tag(w)`, under the same condition SB-6b sets for a fix (visible, `Self` only as a plain
   parameter). A non-generic deeper level keeps SB-6b's `Word.tag` fix.
4. **#539 item 2.** `Each.each(fn(x: LongWord) -> Int { 1 })`, `fn each(f: fn(Self) -> Int)`,
   stays `type-bound-not-satisfied` (DOC-SPEC 12: a refinement does not implement an interface
   with a member that takes `Self` "inside a function type"). The message names the member and why.

**Out of scope.** A bare generic type path reaching an interface impl's members (`Bag.tag(b)`,
`Few.mk()`), which DOC-SPEC 6 l.558 presupposes but ruled IP-6 excludes: ruling #568, not built, since it reverses a ruling and turns accepted `I.f` calls into E0199.
Aligning RC-8b's "held nested is fixed by the first argument" with IV-22n: deferred #569.
`Self` across packages (#552).

## Design

All in `crates/agl-check/src/types/`.

**A. IV-22n settle (`infer/member.rs` `resolve_iface_route`).** Keep the `selves` gather loop, then
settle in a second step, not from `selves.first()`:
- *Quiet.* If any `Self` argument's chain meets a cycle or the cap (`meets_cycle`), settle nothing:
  its `type-refinement-cycle-forbidden` is the report.
- *Pin.* Every `SelfArg` with `from == Value` (a component a value carries) is an equality
  constraint. The first in source order pins `Self`; a later one whose type differs is
  `type-value-mismatch` at it (want = its parameter with `Self` at the pin), and the call settles
  nothing more (one report).
- *Join.* With no pin, `Self` is the join of the plain and built `SelfArg`s, as RC-8b joins: the
  first level of the first one's chain that every other one lies at or below. A literal takes no
  part while a non-literal is present (it is checked at `L` below, like a receiver's literal), so
  `Two.two(t, 5)` and `Two.two(5, t)` (`impl Two for Tiny`) both settle at `Tiny`; all literals
  default as today. Arguments with no common level (`Two.two(t, "a")`) are `type-value-mismatch`
  at the first, in source order, whose root differs from the first argument's. Another module's
  `pub opaque` refinement beside its base is RC-12's `type-opaque-construction-forbidden` at the
  base value, in either order (`Two.two(c, s)`, `Two.two(s, c)`). Reuse `infer/join.rs`'s level
  join where its entry point fits; else one small level-join helper beside `level_at` in `env.rs`.
- *Settled level* `S` = pin, else join. *Impl level* `L` = first level of `S`'s chain with
  `impl_here` (unchanged, IV-22b).
- *No impl.* When no level of `S`'s chain has the impl, `type-bound-not-satisfied` is reported at
  the first `Self` argument, in source order, that does not lie at or below the impl level of the
  first argument's chain (the first argument itself when its chain has none); the message names
  `S`. So `Low.low(lw, w)`, `Low.low(w, lw)`, `Low.low(lw, sw)`, `Low.low(sw, lw)` (`impl Low
  for LongWord`) report at `w` / `sw` in both orders.
- *Checks.* Every plain argument and every built component is checked **at `L`**, the level whose
  impl runs, as IV-22h already does for later plain arguments (refine site at `L`;
  `contract-refinement-not-proved` where not proved; `type-value-mismatch` where off `L`'s root,
  `Mix.mix(5, ys)`). It is not compared with the pin, so `Mix.mix(w, ys)` and `Mix.mix(sw, ys)`
  are accepted. Every value component other than the pinning one must equal `S` (above).
- *Judgement.* `by_value` becomes "a pin exists" (not "the first `SelfArg` is a value"). With a pin
  and `L != S` the interface path is the one spelling (IV-22k); otherwise IV-22h/IP-6 as today.
  The E0240/E0351 site (`first`) is the first `SelfArg` whose type is `S`, else the first.

Where this differs from RC-8: RC-8b fixes a parameter held both bare and nested by the first
argument; `Self` here is pinned by a nested value wherever it stands (the ruling), and a literal
does not settle it. RC-8b is not changed (#569).

**B. SB-6c, one helper (`infer/member.rs`).** Extract `resolve_path`'s `same` test into
`fn short_form_reaches(&self, at: &Ty, member: &str, item: &Item) -> Reach` with
`Reach::{Same, Other, Ambiguous}` (ordinary method lookup, IV-22f order). In the `PathKind::Type`
arm: `Same` → today's receiver advice and fix; `Other` or `Ambiguous` → the message names the
interface path ("... `w.m()` does not reach it: call it as `M.m(x)`"; wording the builder's) and,
when the interface can be named here (`qualifier_in`, as IP-6) and the shape fits, a safe fix
rewriting the callee to `M.m`. The interface is the item's impl's. Every other site that tests
"same item" before `receiver_fix` uses the helper.

**C. IV-22m fix through a generic level (`deeper_path_member`).** Where `level` is generic
(`args` non-empty) and the item is an interface's (`iface` is `Some`), `plain && uses.in_params`,
and the interface is visible and nameable here: the safe fix rewrites the callee to the interface
path `I.f` (qualified as IP-6 writes it). Otherwise no fix and the "call it as `I.f`" advice stays.
An inherent item on a generic deeper level gets no fix (its interface path does not exist).

**D. IV-22m message (`env.rs` `refinement_lacks`/`yields_self`, `infer/member.rs` ~2658,
`kinds.rs` ~677).** `yields_self` returns the first disqualifying member and reason (returns
`Self`, takes `mut self`, takes `Self` as `mut`, takes `Self` inside a function type); the memo
stores it. Both messages end "...: a refinement does not take `Each` from its base, as its member
`each` takes `Self` inside a function type". Four blessed cases change text (1295, 1317, 1370,
1413); in-rule.

## Errors and recovery

| Code | Where | After it |
| --- | --- | --- |
| `type-value-mismatch` | second value component that differs from the pin; plain argument with no common root | call `Unknown`; nothing else |
| `contract-refinement-not-proved` | plain or built `Self` argument not proved at `L` | unchanged (refine site) |
| `type-opaque-construction-forbidden` | opaque refinement beside its base in a join | RC-12 site; call `Unknown` |
| `type-bound-not-satisfied` | no level of `S` has the impl (site above); refinement lacks the interface (names the member) | `Unknown` |
| `call-method-receiver-missing` | type path to a method the short form does not reach: names `M.m`, fix to it | one report |
| `name-member-unknown` | refinement type path to a deeper generic level: fix to `I.f` when `Self` is plain | one report |
| `type-refinement-cycle-forbidden` | a `Self` argument's chain meets a cycle | settle quiet |

## Spec gaps

- **IV-22n** (ruled on #543): pin, then join (literals aside), then `L`; plain and built checked at
  `L`; report sites above. Amends IV-22h "first plain-`Self` argument" and IV-22k "their order is
  #543".
- **SB-6c**: E0199's advice on a type path names the interface path when the short form reaches a
  different item or is ambiguous. Amends SB-6b (DOC-SPEC 5 states the rule).
- **IV-22m**: on a generic deeper level the safe fix is the interface path (IP-6 makes it the one
  spelling); `Self` in a function type stays E0240 (DOC-SPEC 12), naming the member. Amends IV-22h
  and SB-6b ("on a generic level no fix is safe yet (#539)") and IV-22k ("not through a function
  type, #539").

## Cross product (position × level × order)

Levels: own, deeper package (`Word` under `LongWord`), deeper generic (`Few<T>` under `Two<T>`),
other module (`lib.Word`). Order: both orders wherever there are two `Self` positions.

| Position | own | deeper package | deeper generic | other module |
| --- | --- | --- | --- | --- |
| plain | 0108 (kept); literal both orders 1426 | 1319 (kept); join, no-impl sites both orders 1426 | 0128 `Tag.tag(w)`; 1428 `Two.tag(w)` fix `Tag.tag` | 0122/1377 (kept); opaque join both orders 1426 |
| nested value | 0116 (kept) | 0126 both orders, 6 permutations; disagree both orders 1426 | 0128 `Many.many(ws)` | 0122 (kept) carried `List<lib.LongWord>` |
| nested built | 1347 (kept) | 0126 permutations; plain at `L` 1426 | 0128 `Many.many([w])` (one spelling, IP-6) | 1377 (kept) built `[lw]` |
| function type | 1427 (E0240 names `each`) | 1427 | same rule (DOC-SPEC 12), no separate case | same rule |

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0126-interface-path-self-settled-over-arguments` | accepts | IV-22n: `Mix.mix(w, ys)`, `Mix.mix(sw, ys)`, `Xim.xim(ys, w)`; plain/value/built in 6 orders; open-level sibling join both orders |
| `check/1426-interface-path-self-pins-disagree` | rejects | IV-22n: values differ (both orders); sibling join E0199 `Word.two`; no impl at the join (`(lw, w)`, `(lw, sw)`, both orders); plain at `L = LongWord` (E0700); literal beside `Tiny` both orders; no common root; `Mix.mix(5, ys)`; opaque beside base both orders |
| `check/0127-refinement-type-path-hidden-method` | accepts | SB-6c: `M.m(w)`; two levels down; `A.a(lc)` where `lc.a()` is ambiguous; `Word.each(fn(x: Word) ...)` |
| `check/1427-refinement-type-path-hidden-method` | rejects | SB-6c: `LongWord.m(w)` fix `M.m`; two down; `Code.a(lc)` ambiguous short form fix `A.a`; unhidden control keeps receiver advice. IV-22m: `Each.each(fn(x: LongWord) ...)` names `each` |
| `check/0128-generic-refinement-interface-path` | accepts | IV-22m: `Tag.tag(w)`, `Tag.tag(lw)` (other module), `Many.many([w])`, `Many.many(ws)` on a generic level |
| `check/1428-generic-refinement-type-path` | rejects | IV-22m: `Two.tag(w)`, `lib.Two.tag(lw)` fix `Tag.tag`; result-only `Self` and no-`Self` `mk` no fix |
| `fix/0009-refinement-and-generic-path-fixes` | fix | `M.m(w)`, `A.a(lc)`, `Tag.tag(w)` apply; result checks clean |

## Review

- spec-reviewer (design, d94af5ac): fix-then-ship with part C (bare generic type path reach) cut —
  it collides with ruled IP-6; 7 MAJOR fixed in this revision (C cut to ruling #568, fix
  condition single, join report sites, literals, no-common-root/cycle/opaque rows, SB-6c ambiguous
  accept + fix), 3 MINOR fixed (`Mix.mix(sw, ys)`, `Few.mk` gone with C, RC-8b deferred #569).
- spec-reviewer (review, 9d756276): fix-then-ship — 4 MAJOR (Never and string literals in the
  join, interface-path fix where the refinement does not take the interface, coverage) fixed in
  32a668c8; 1 MINOR (`Mix.mix(5, ys)` names the pin) recorded in IV-22n.
- rust-reviewer (review, 9d756276): fix-then-ship — 2 MAJOR (unknown-type cascade, deeper fix
  before arguments typed) and 2 MINOR (quadratic `self_sites` scan, `kinds.rs` double lookup)
  fixed in 32a668c8.
- spec-reviewer (round 2, bf25431e): ship — 1 MINOR (#575, advice for an argument the interface
  path cannot take) fixed in the slice; delta reviewed by both reviewers: ship.
- rust-reviewer (round 2, bf25431e): ship.
