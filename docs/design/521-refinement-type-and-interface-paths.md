# 521: Refinement type paths and interface paths

**Implements:** DOC-SPEC 5 (Method lookup), DOC-SPEC 12 (refinements: a type path reaches `R.of`
and `R`'s own impls). **Pitfalls:** none new. **Status:** built

## Scope

Three deferred checker issues about paths that name a refinement or settle `Self` at one:

- **#521 (SB-6b).** A refinement's type path `R.f` reaches only `R.of` and the items of `R`'s own
  impls (inherent or interface), never a deeper level's. Today `type_member` looks `f` up through
  `Env::member`, which searches every level of the chain, so `Tiny.tag(s)` (only `impl Tag for
  Int`) and `LongWord.tag(w)` (only `impl Tag for Word`) are accepted.
- **#522 (IV-22k; the issue's title says IV-22i, which decisions.md already uses for #511).** On
  an interface path `I.f(...)` with no receiver, `Self` written inside a parameter type
  (`List<Self>`, `Option<Self>`, a tuple) settles at the argument's matching component, at that
  component's own refinement level, as a plain-`Self` parameter does under IV-22h.
- **#527 (IP-6c).** An interface path with no receiver whose call has the wrong shape (arity,
  labels) reports the shape's E0200 alone: no E0210 for an unsettled `Self`.

Out of scope, deferred: `Self` at a refinement from another module (#538, pre-existing false
E0240); a fix through a generic level, and `Self` inside a function-typed parameter (#539); the
advice for a type path to a hidden method (#542); order of nested values (#543); a refined
container passed to a generic call (#544, pre-existing).

## Design

All in `crates/agl-check/src/types`.

1. **Own-level lookup.** `Env` gains `member_here(&self, t, name) -> Found`: `inherent_here`
   then `iface_here` on `t` alone (no `levels`). In `infer/member.rs::type_member`, when `t` is a
   refinement and `member != "of"`, the path looks the member up with `member_here` first; what
   it finds is the item (so `LongWord.make()`, with `LongWord`'s own `impl Mk` and an inherent
   `make` on `Word`, is `LongWord`'s `make`, typed by its impl). When the own level has nothing,
   the chain lookup (`Env::member`) runs: a member with a receiver keeps today's route (`R.m(x)`
   is the short form's second spelling, at any level); a constant or a function with no receiver
   is a deeper level's, E0199 through `refinement_path_member` (see Errors). Nothing found at any
   level is today's E0199.
2. **Nested `Self`.** In `resolve_iface_route`, `selves` today collects the arguments whose
   parameter is exactly `self_ty`. It becomes: for each argument in order whose parameter type
   contains `self_ty`, walk the parameter type and the argument's type together through type
   arguments of a named or prelude type and tuple elements, positionally (not through function
   types, #539), and take the argument-side type at the first position where the parameter side
   is `self_ty`. The argument's type is read as synthesized, before it is unified with the
   parameter type: unification can strip a refinement. A position whose shapes differ settles
   nothing; one whose argument side is still an unresolved variable (`[]`, `None`) settles
   nothing either, so with no other argument it is IP-1's E0210, as today. A literal whose
   elements sit at different levels (`[w, lw]`) settles at their join, `Word`. Plain and nested
   parameters count alike: the first argument that settles wins, in argument order.
3. **Judging a nested settle (IV-22k).** IV-22h judges the path from the level `L` whose impl runs:
   it is a second spelling when `L.f` takes the same arguments. At a nested position that holds
   for a component *built at the argument* (a list or tuple literal's elements, a constructor's
   argument such as `Some(lw)`): each element is checked against `L` and widens to it, so
   `Many.many([lw])` is E0199 with the fix `Word.many`, like `[w]` and `[w, lw]`. A component
   *typed by a value* (a variable, a call, a field) does not widen, since a type argument is
   invariant: `xs: List<LongWord>` takes no `Word.many`. So a nested settle from a value at a
   level nearer than `L` leaves the interface path as the call's one spelling (IP-6), accepted.
   A refined container (`f: Few<LongWord>`, `Few<T> = List<T> len ..`) is walked down its levels
   until its head meets the parameter's; it is a value, so the same holds. Every later argument
   whose parameter mentions `Self`, plain or nested, is checked at `L`, as IV-22h checks plain ones,
   so order does not matter for them (`Mix.mix(lw, xs)` and `Xim.xim(xs, lw)` with `xs: List<Word>`
   are the same E0199). A later *value* at a nested position is checked invariantly at `L`, so for
   values order still matters (`Mix.mix(w, ys)`, `ys: List<LongWord>`, is E0200 while
   `Xim.xim(ys, w)` is accepted): #543. To join arguments, `Self` of a receiver-less interface
   path is a type argument of the call (RC-8). E0240 and E0351 as IV-22h, at the argument. An argument whose shape differs from
   its parameter's (`Many.many(w)`) settles nothing and its E0200 is the one report: no E0210.
4. **Shape.** With no receiver and `!pc.shape_ok`, `resolve_iface_route` returns `Ty::Unknown`
   with no report: nothing settled `Self`, and the E0200 raised in `infer.rs` is the one report.
   With a receiver, `Self` is the receiver's type whatever the shape, so its E0240/E0199 stay:
   they have a root cause of their own.

## Errors and recovery

- **E0199, refinement type path to a deeper level.** Span: the member name, as today. Message:
  ``type `LongWord` has no associated function or constant `tag`: a refinement's type path
  reaches only `of` and its own items, and `tag` is `Word`'s``. When no fix is offered, the function has a
  parameter that mentions `Self` and the level is an interface impl, the message adds `` call it
  as `Tag.tag` ``. Safe fix, replacing `LongWord.tag` with the level's type path, only when all hold:
  the member is visible from this module (a private item of another module gets no fix; the
  E0199 stays the one report), the level is a package type this file can name, written as IP-6 writes it (qualified when the
  file names it so); the level is not generic; `Self` appears in the function's signature only as
  a plain parameter type. Otherwise no fix. The call's type is `Unknown`: no cascade.
- **E0199 / E0240 / E0351 / E0210 for nested `Self`:** as IV-22h and IP-1, at the argument that
  settled `Self` (the whole argument, `[w]`), or at the path when none did.
- **Shape, no receiver:** E0200 only.

**Breaking.** SB-6b rejects programs accepted today (`LongWord.tag(w)`, `Tiny.tag(s)`), and
IV-22k turns some E0240 into E0199 (`Many.many([w])` with `impl Many for Word`). No existing
conformance case is known to flip (checked 0102, 0105, 0108, 0111, 0160); any blessed change to
an existing case outside the plan below is a finding at step 6.

## Spec gaps

- **SB-6b.** DOC-SPEC 12 says the type path reaches `R`'s own impls; it says nothing of a deeper
  level of a refinement of a refinement. Reading: "own" means `R`'s level only, as for a base's
  associated functions (SB-6). Fix only where the fixed path takes the same arguments.
- **IV-22k.** The spec is silent on where `Self` settles from a nested occurrence. Reading: the
  matching component, at its own level, judged by DOC-SPEC 5 (a path the short form reaches is
  E0199). So #522's `Many.many([w])` with `impl Many for Word` is E0199 with the fix `Word.many`,
  not accepted as the issue's text says (design review agreed: not open). `Many.many(xs)`,
  `xs: List<LongWord>`, is accepted: `Word.many(xs)` cannot take `xs`.
- **IP-6c.** Not a spec gap: one diagnostic per root cause. Only the receiver-less form drops
  reports; a receiver's `Self` is a cause of its own.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0114-refinement-type-path-own-level` | accepts | `Word.tag(w)`, `Word.tag(lw)`, `Word.make()`; `LongWord.make()` with its own `impl Mk` beside `Word`'s inherent `make`, typed `LongWord` — SB-6b |
| `check/1339-refinement-type-path-deeper-level` | rejects | E0199: `Tiny.tag(s)` (no fix, names `Tag.tag`), `LongWord.tag(w)` and `LongWord.make()` (fix `Word.`), `LongWord.many(xs)` with `List<Self>` (no fix), a generic deeper level (no fix), `b.LongWord.tag(w)` across modules — SB-6b |
| `check/0116-refinement-interface-path-nested-self` | accepts | open level, `t: Tiny`: `Many.many([t])`, `Opt.opt(Some(t))`, `Opt.opt(o)` with `o: Option<Tiny>`, `Pair.pair((t, 1))`; `Many.many(xs)` with `xs: List<LongWord>` and `impl Many for Word`; nested and plain `Self` in both orders — IV-22k |
| `check/1347-refinement-interface-path-nested-self-second-spelling` | rejects | E0199 fix `Word.many` for `Many.many([w])`, `Many.many([w, lw])`; `Opt.opt(Some(w))` — IV-22k |
| `check/1349-refinement-interface-path-nested-self-no-impl` | rejects | E0240 at `[w]`: no level of `Word` implements `Many` — IV-22k |
| `check/1352-interface-path-nested-self-unsettled` | rejects | E0210 alone for `Many.many([])`, `Opt.opt(None)`; E0351 for `Many.many([u])`, `u: A \| B` — IV-22k, IP-1 |
| `check/1350-interface-path-wrong-arity` | rejects | E0200 alone for `Mk.mk(a)`, `Mk.mk()`, `Mk.mk(a, a, a)`; with a receiver, `Show2.show2(p, 1)` keeps E0200 and E0240 — IP-6c |
| `check/1351-interface-path-wrong-labels` | rejects | E0200 alone for a missing label, an unknown label and labels out of order on `fn mk(x: Self; y: Self, z: Int)` — IP-6c |

## Review

- spec-reviewer (design, be2ec708): fix-then-ship — 5 MAJOR fixed in this revision; 3 MINOR fixed; cross-module E0240 deferred (#538), generic-level fix and function-typed `Self` deferred (#539)
- spec-reviewer (review, 74ea96fe): fix-then-ship — 1 BLOCKER, 5 MAJOR fixed in 81ca4db8, db2e9ea2; 1 MINOR deferred (#542)
- rust-reviewer (review, 74ea96fe): fix-then-ship — 2 MAJOR, 2 MINOR fixed in 81ca4db8; test gap for the `Never` filter and the `join_level` fallthrough left (no case can tell them apart)
- spec-reviewer (review round 2, 7b025064): ship
- rust-reviewer (review round 2, 7b025064): fix-then-ship — 1 MAJOR (failed argument gave E0210 too) fixed in the record commit, pinned in 1352
