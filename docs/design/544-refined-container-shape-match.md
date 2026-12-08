# 544: A refined container matched against a generic parameter

**Implements:** DOC-SPEC 4 (subtyping, place 1), 6 (type arguments), 12 (refinements). **Issues:** #544, #538. **Status:** built

## Scope

- **#544.** `fn k<T>(xs: List<T>) -> Int` called as `k(f)` with `f: Few<LongWord>`
  (`type Few<T> = List<T> len 1..=9`) is a false E0210. DOC-SPEC 12: "A refined value is accepted
  wherever its base type is expected", so `f` is a `List<LongWord>` and `T = LongWord`.
- **#538.** Does not reproduce at `8546aeb6`. The issue's two-module package (`app.lib` declares
  `Word`, `LongWord`; `main` has `impl Tag for lib.Word`; `Tag.tag(w)` with `w: lib.Word` or
  `lib.LongWord`) gives IV-22h's E0199 with the safe fix `lib.Word.tag`, as expected; so do the
  `pub opaque` form and IV-22k's nested `Self` across modules. This slice pins the cross-module
  behaviour with cases and amends IV-22h to say it holds across modules. It closes #538 with those
  cases as regression pins.
- **Out of scope.** Across *packages* (a path dependency), `Tag.tag(p)` with `p: lib.Pt` is
  accepted with no E0199 for any type, refinement or not, while `lib.Pt.tag(p)` is accepted too.
  That is E0199's reach across packages, not the level walk: #552.

## Design

There is one walk down a type's refinement levels, `Env::levels` (`types/env.rs`), which yields
each level with its type arguments substituted. This slice adds one helper on top of it, in
`types/env.rs` next to `levels`:

```rust
/// The first level of `t`'s refinement chain whose head is `head`, its
/// type arguments substituted: `Few<LongWord>` at `List` is `List<LongWord>`.
pub(crate) fn level_at(&self, t: &Ty, head: &Def) -> Option<Ty>
```

Callers:

1. **`infer/join.rs` `fixed_at`**, the `Named` arm, **only where `fixed_at` is entered at a
   value's own top** (from `values_at`: a name, a call result, or a leaf of a built argument such
   as `(f, 1)` or `Some(f)`), never when it recurses through its `Named`, `Tuple` or `Fn` arms.
   There a refined container is a subtype of its base (DOC-SPEC 4, place 1); one level down there
   is no covariance, so `(Few<LongWord>, Int)` against `(List<T>, Int)` stays one E0200 and adds
   no value for `T`. At the top (`fixed_top`), when the heads differ (two names, or a name and a
   tuple):
   - Common level: match at the first level of the parameter's chain whose head is in the
     argument's chain, against the argument's level there (`level_at`). This covers the argument
     deeper (`k(f)`: the parameter itself, `List`), the parameter deeper (`m<T>(xs: Few<T>)` given
     `List<LongWord>`), and sibling refinements of a shared base (`Fewer<T>` given `Other<Int>`,
     both refining `Few`: at `Few`). The argument fixes `T` there (RC-8h), never widened; only the
     unifier's E0700 or E0200 is reported.
   - First, whatever the heads (a `String` or a literal at `Ca<T>` too), when the parameter's or
     the argument's chain has no root (E0254, `Env::root` is
     `Unknown`): mark the join `rootless` (a flag on the walk, reset per argument join). Its other
     values are still joined and report their own conflicts; then the variable settles quietly at
     `Unknown` (IV-19: a bad declaration's uses report nothing more).
   - else nothing (the unifier reports the E0200).
2. **`infer/member.rs` `nested_self`** replaces its inline `levels(..).find(head == d)` with
   `level_at`. Behaviour unchanged (IV-22k).

`values_at` zips a built value's slots (a literal, or a generic call planned as a container) and
its open slots against the parameter's type arguments only under the same head. With differing
heads it zips at the parameter's level with the value's head (`["ab"]` at `Few<T>` is zipped at
`List<T>`, so its leaves are still joined and proved one by one). With no such level but the
value's chain reaching the parameter's head (`mkf(big())`, `Few<T>`, at `List<U>`), each argument
of the value's level there that is one of its own slots, bare, takes that slot's children
(`built_at_base`); any other is fixed at the level: `mkp(w)` of `Pairs<T> = List<(T, Int)>`
gives `first(mkp(w))` `U = (Int, Int)`. The value is re-recorded at its own head through the same
map (`Few<Int>`, not `List<Int>`). Otherwise it goes to `fixed_top`.

`holds_self` and `put_self` walk the *parameter* type only (where `Self` sits), never an argument,
so there is nothing to step there; they stay as they are. No third walker: `Infer::refinement_chain`,
`Env::chain` and `Env::root` keep their own jobs (join, declaration validation, root).

Opacity: `Few` `pub opaque` in another module still assigns to `List<lib.LongWord>` outside it
(checked at `8546aeb6`), so the walk agrees with assignability.

## Errors and recovery

No new diagnostics; the slice removes E0210s. After it:
- `k(w)`, `w: Word`: one E0200, as today. A refined container one level down (tuple, `Option`,
  function parameter): one E0200, as today.
- `k2(f; b: ["ab"])` and `k2(["ab"]; b: f)`, `f: Few<LongWord>`: `T = LongWord`, so one E0700 at
  `"ab"` in either order (RC-8c: a leaf at a fixed position is proved). `k2(f; b: g)`,
  `g: Few<Word>`: one E0200 at `g`. `first(f)` returned as `Option<Word>`: one E0200.
- `m(xs)` (`m<T>(xs: Few<T>)`, `xs: List<LongWord>`) and `mm(f)` (`Fewer<T>` given
  `Few<LongWord>`): the E0700 alone, no E0210.
- `k(a)` with `a` of a cyclic refinement, or of `Lead<T> = Ca<T> len 1..=2`; `tup(a)` at
  `(List<T>, Int)`; `opt_of(a)` at `Option<T>`; `mc(l)` with parameter `Ca<T>` given `List<Int>`:
  the E0254 at the declaration alone. `k3(a, ys: b, zs: c)` with `b: List<Int>`,
  `c: List<String>`: the E0254 and the E0200 at `c`.
- `mm(s)`, `s: Other<Int>` (`Other` and `Fewer` both refine `Few`): the E0700 alone.
- `first(mkp(w))` matched as `Option<Int>`: E0200 (`(Int, Int)`); `first(mkn(w))` of
  `Nest<T> = List<List<T>> len 1..=3` returned as `Option<Word>`: E0200.
- `k4<T, U>(xs: List<T>) -> Option<U>` given `f: Few<LongWord>`: only the binding's E0210, as
  with `f: List<LongWord>`.

Deferred, outside the argument-side walk: a literal at a refined container *expected* type
(`fn a() -> Few<Word> { ["abc"] }`) is a false E0200 (#551); an interface path across packages
misses E0199 for every type (#552, INV-8).

## Spec gaps

None new: DOC-SPEC 12 decides #544. Records: amend **RC-8b** (a refined container argument is
matched at its level with the parameter's head, args substituted, only at the argument's own top,
never inside a tuple, type argument or function type; RC-8h's fixing applies there) and **IV-22h**
(holds for a refinement declared in another module of the same package; the fix names the level's
qualified path, `lib.Word.tag`; across packages, #552).

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0121-refined-container-generic-arg` | accepts | #544: `Few<LongWord>`, two-level `Fewer<LongWord>`, non-generic `Names`, `Ints = Few<Int>`, `Pairs<Word>` gives `(Word, Int)`, `Swapped<Int, Word>` gives `(Word, Int)`, parameter `Few<T>` given `Fewer<LongWord>`, built `(f, 1)` and `Some(f)`, a call result, result `Option<T>` observed as `LongWord`, another module's `pub opaque` container |
| `check/1376-refined-container-generic-arg-unsettled` | rejects | `k(w)` one E0200; carried in a tuple, an `Option`, a function parameter: one E0200 each; `k2` literal either order: E0700; `k2(f; b: g)`: E0200; not widened: E0200; `m(xs)`, `mm(f)`: E0700 alone; cyclic: E0254 alone; `k4(f)` as `k4(list)` |
| `check/0122-cross-module-refinement-interface-path` | accepts | #538: `lib.Word.tag(w)` at `lib.Word`, `lib.LongWord`; nested `Many.many(f)` with a carried `List<lib.LongWord>` and `lib.Few<lib.LongWord>` |
| `check/1377-cross-module-refinement-interface-path-second-spelling` | rejects | #538: `Tag.tag(w)` at `lib.Word`, `lib.LongWord`, opaque `lib.Word`: E0199 fix `lib.Word.tag`; built `Many.many([lw])`: E0199 fix `lib.Word.many` |
| `fix/0008-cross-module-interface-path` | fix | the `lib.Word.tag` / `lib.Word.many` fixes apply and the result checks clean |
| existing `check/0116-refinement-interface-path-nested-self`, `0160`, `0161`, `0092`, `0093`, `0105-nested-generic-call-joins` | unchanged | no regression |

## Review

- spec-reviewer (design, d21071e7): fix-then-ship — 6 MAJOR fixed in the note (top-only step, param-side step, cycle quiet, values_at zip left alone, rejecting pins for fixing, #551 deferred), 3 MINOR: cases added, #552 deferred
- spec-reviewer (review, 251c0252): fix-then-ship — 4 MAJOR fixed in aaec2e68/6373c260 (built refined result zipped head-blind, rootless at tuple and parameter side, decisions written)
- rust-reviewer (review, 251c0252): fix-then-ship — 1 MAJOR (rootless marker swallowed a second root cause) and 1 MINOR (marker → flag) fixed in aaec2e68
- spec-reviewer (review round 2, 626f3b85): fix-then-ship — 2 MAJOR (built refined call no longer joined; rootless missed for a non-named argument) fixed in a5d54e37
- rust-reviewer (review round 2, 626f3b85): 1 MAJOR (quadratic common-level search) fixed in a5d54e37
- Deferred: #551 (literal or known type at a refined expected type), #552 (E0199 across packages), #560 (built call leaf unproved when a fixed refinement wins the join; pre-existing for plain containers)
