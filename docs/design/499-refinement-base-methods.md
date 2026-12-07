# 499: A refinement's base methods first; refined iterables and `Self` paths

**Implements:** DOC-SPEC 5 "Method lookup" (rev 528, ruling #503), DOC-SPEC 12 ("a refined value
is accepted wherever its base type is expected"). **Issues:** #517 (IV-22f), #509 (IV-22h),
#499 (IN-R4). **Status:** built

## Scope

1. **#517.** Method lookup on a refinement tries the inherent methods of every level of its chain
   (a level's own `impl R { … }` and a root's listed members) before any interface method of any
   level. Today `Env::method_of` (`types/env.rs`) takes the nearest level that has *any* hit, so
   `w.len()` runs `Word`'s `Lenny.len`. After: `w.len()` runs `String.len`; `Lenny.len(w)` is the
   one spelling of the hidden interface call and is not E0199. Breaking: `feat(check)!`.
2. **#509.** `I.f(w)` whose `f` takes `Self` in a non-receiver parameter (`fn tag(x: Self)`)
   settles `Self` at the argument's own type, refinement level kept, as a receiver does. Today
   `resolve_iface_route` (`types/infer/member.rs`) reads `self_ty`, which unification stripped to
   the root, and reports a false E0240 "`String` does not implement `Tag`". With `Self` at the
   argument's level the path is then judged as for any type (IP-6): where the impl that runs is
   on a package level of the chain (the argument's own or a deeper one), `Tag.tag(w)` is a second
   spelling of that level's `Word.tag(w)`, E0199 with that safe fix; where it is on an open level
   (a primitive root, `impl Tag for Int`, `t: Tiny`), the path stays accepted, as IP-4 keeps it
   for `Int` itself. The issue's "accepting case" is the open-root one; its intent, no false
   E0240, holds for all.
   Also breaking: `Dbl.dbl(p)` with `fn dbl(x: Self) -> Self`, `impl Dbl for Int`, `p: Pct`
   (`Int` refined) was accepted, `Self` stripped to `Int`; it is now E0240 at the argument, as
   IV-14 requires (a refinement does not take an interface whose members hand back `Self`).
3. **#499.** A `for` loop's iterable that is a refinement is walked as its root
   (`Env::root`, type arguments put in): `Short`, a chain `Shorter`, generic `Few<Int>`, a refined
   `Map`. A refinement whose root is not walkable stays E0200, naming the refinement.

Out of scope: two inherent members of one name on two levels (nearest wins, unchanged, IV-22).
Deferred: a refinement's type path reaching a deeper level's impl (`Tiny.tag(s)`,
`LongWord.tag(w)`), #521; `Self` nested in a parameter type (`fn many(xs: List<Self>)`), #522.

## Design

- `Env::method_of`: two passes over `Env::levels(t)`. Pass 1, per level nearest first: the
  level's own inherent `method`, then its `std.member` (a prelude root's listing); first hit is
  `Own`/`Std`. Pass 2, per level nearest first: the rest of `method_here` (type-parameter bounds,
  interface impls, E0220 `Ambiguous` among one level's impls). Split `method_here` into
  `inherent_here` and `iface_here`; no other caller changes. `member()` callers (calls, method
  values, the E0199 decision in `resolve_iface_route`) all see the new order.
- `resolve_iface_route`: with `env.member(&r, …)` now `Own`/`Std` for a hidden member, the
  `Found::Iface` arm is not reached and the path falls to `open` (no E0199). The interim guard
  ("an inherent `member` on another level … waits on ruling #503") is now unreachable: remove it.
  The SB-1b root-lists-member guard in `refined` stays (it is the same rule at the root).
- `Self` on the interface path (#509): when `receiver` is `None`, take `r` from the first
  argument bound to a parameter the interface declares as plain `Self`, if any; else `self_ty` as
  today. Several `Self` parameters: the first settles `Self`, as the receiver does; the rest
  are checked at the level of the impl that runs, so argument order does not matter
  (`Mk.mk(t, i)` and `Mk.mk(i, t)` with `t: Tiny`, `i: Int`, impl on `Int`).
- `reaches` / `type_fix` (`member.rs`): with no receiver, the E0199 test and fix are judged at
  `runs`, the nearest level of `R` whose own impls include the interface: the fix writes that
  level's type path (`Word.tag`), never `LongWord.tag`, since a refinement's type path does not
  reach a base's impl (SB-6). An open level (`Int`) is not closed, so `check/0105`'s
  `assoc_root` (`Tag.tag(s)`, `s: Tiny`, impl on `Int`) stays accepted. A generic level
  (`impl Tag for Few<Int>`) gets no E0199: a type path does not reach a generic type's impl
  today (`Box.tag(b)` is E0199 for any generic `Box`), so the fix would not be safe (#521).
- Receiver-less E0240 and E0351 report at the argument that settled `Self` (the receiver form
  already did); a union as `Self` of a function with no receiver gets its own E0351 wording. The dispatch fact records that type (as the receiver branch already does with
  `d.self_ty = r`), so lowering picks the nearest level's impl (IV-22b). The E0240 message for that
  case says "cannot take it", since an argument was given.
- `loop_element` (`types/infer.rs`): if `shallow(t)` is a refinement (`refinement_base` is
  `Some`), match on `env.root(&t)` instead; an `Unknown` root (cycle, cap) is silent; E0200 still
  names the written type.
- Runtime: `w.len()` lowers through the checker's `Found::Std`/`Own` choice; no interpreter change
  expected beyond what the dispatch fact already carries.

## Errors and recovery

No new codes. E0199 is no longer reported for `I.m(w)` where an inherent member of any level hides
`I.m`. E0240 (#509) names the refinement, not its root. E0200 on a `for` iterable: one per loop,
none for a refinement of a walkable type. A chain on a cycle or past the cap stays silent
(E0254 is its report).

## Spec gaps

- IV-22f (ruled, #503): amends IV-22/IV-22b's "nearest level wins" to apply within inherent
  members and within interface members separately, inherent first across the whole chain.
  Consequences: E0220 between two interfaces of one level is no longer reached where any level
  has an inherent member of that name; a method value `l.m` is the inherent one. Recorded as a
  new row that amends IV-22b and SB-1b (SB-1b's "which one `w.m()` runs is ruling #503" guard is
  gone); the existing rows are not rewritten (the file merges by union).
- IV-22h: a non-receiver `Self` parameter settles `Self` at the first such argument's own level,
  and `I.f(w)` is then a second spelling only where the impl is on that level. Spec:
  DOC-SPEC 5 treats `I.f(x)` as `x`'s call; reading keeps IV-22b.
- IN-R4: DOC-SPEC 12's "accepted wherever its base type is expected" covers the `for` iterable;
  the element type is the root's.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0107-refinement-base-method-hides-interface` | accepts | #517: `w.len()` is `Int` (`String.len`) at 1 and 2 levels, no E0220 with two interfaces; `Lenny.len(w)` no E0199; bound |
| `check/1316-refinement-base-method-hides-interface` | rejects E0200, E0199, E0220 | #517: `w.len()` is not the impl's `String`-returning `len`; `l.title` / `l.limit` name the declaring level; E0220 kept where no level has an inherent `go` |
| `check/0108-refinement-interface-path-self-param` | accepts | #509: impl on open root `Int`: `Tag.tag(t)`, `Mk.mk(t, i)`, `Mk.mk(i, t)` |
| `check/1319-refinement-interface-path-self-param-second-spelling` | rejects E0199 | #509: impl on own or deeper package level, fix `Word.tag` / `Word.mk`, either argument order |
| `check/1321-refinement-interface-path-self-param-arg-span` | rejects E0351, E0240 | at the argument; no-receiver E0351 wording |
| `check/1317-refinement-interface-path-self-param-no-impl` | rejects E0240 | #509: no level implements `Tag`, names `Word`; `Dbl.dbl(p)` on a refined `Int` (IV-14) |
| `check/0105-refinement-interface-path-forced` | accepts (re-bless, no change expected) | `assoc_root` stays accepted; `inherent_below` comment reworded |
| `check/0109-for-over-refined-collection` | accepts | #499: plain, chained, generic `List` refinements |
| `check/1318-for-over-refined-scalar` | rejects E0200, E0254 | #499: refinement of `Int`; a cyclic refinement gives only E0254 |
| `test/0072-refinement-base-method-hides-interface` | runs | `w.len()` = 3, `Lenny.len(w)` = 0, bound = 0, `Tag.tag`, `for` over `Few<Int>` |

## Review

- spec-reviewer (design, 86b63d25): rethink — #509 E0199 interaction with `reaches`; fixed in 44b0da23; deferred #521, #522
- spec-reviewer (design r2, 879f15f4): fix-then-ship — IV-14 `Dbl.dbl(p)` breaking change added to scope and 1317
- spec-reviewer (review, 9cf4add5): fix-then-ship — 1 BLOCKER, 2 MAJOR fixed in 2856b2e9; arity cascade deferred (#527)
- rust-reviewer (review, 9cf4add5): fix-then-ship — 3 MAJOR fixed in 2856b2e9; refined Map/Set `for` not added (`len` on Map/Set is unrecorded); generic `reaches` noted on #521
- rust-reviewer (review r2, 272342bd): ship
- spec-reviewer (review r2, 272342bd): fix-then-ship — 1 BLOCKER (a nearer level's other interface with the same function name hides the E0199 at `runs`), 1 MAJOR (`forced` with no receiver on a refinement gives a false E0200) open
- second fix pass (d80c4d76, approved by the wave coordinator after round 2; no third review): both round-2 findings fixed, pinned by `check/1319-refinement-interface-path-self-param-second-spelling` (`nearer_other`), `check/0111-refinement-interface-path-hidden-by-inherent`, `check/1338-refinement-interface-path-hidden-by-inherent`; nested `Self` in `forced` noted on #522
