# 477: Refinements over a generic base

**Implements:** DOC-SPEC 12 (refinements: "A refined value is accepted wherever its base type
is expected"; a bound is a value of the base, decision SR-G2), DOC-SPEC 4 (generics: "type-checked
once, where it is defined"). **Issues:** #477, #490. **Status:** built

No scout: the slice is a few functions already read (`unlisted_bounds` in
`types/refine_decl.rs`, `unify_top` in `types/infer.rs`, `Env::root_applied` from design 455).

## Scope

One root cause: a refinement over a generic base is related to its base through `Env::root`,
which does not put the refinement's type arguments in for its own parameters. `Few<Int>`'s root
comes out as `List<T>`, with `Few`'s own `T`.

- **#490 (use side).** A `Few<Int>` where a `List<Int>` is expected (argument, `let`
  annotation, return, a join with a `List<Int>`, `==` against one) is a false E0200. The same
  path turns #477's `fn k() -> E<Int> { [1] }` into E0200 instead of IV-9's E0700.
- **#477 (declaration side).** `type S<T> = List<T> in [1]..=["a"]` is silent: SR-G2d leaves
  the bounds of an unlisted form unread when the root mentions a type parameter.

Out of scope, deferred:
- #498: a cycle of bases through a type argument (`type X = W<X> in …`) is not E0254. After
  this slice its uses are silent (they were a false E0200).
- #499: `for` over a refined list is a false E0200 (pre-existing, not generic).

## Design

1. `unify_top` (`types/infer.rs`): relax both sides with `env.root_applied`, not `env.root`.
   A chain substitutes at each level, so `type S<A, B> = R<B, A> in ..` over `type R<A, B> =
   Result<A, B> in ..` has `S<Int, String>`'s root `Result<String, Int>`.
2. Every `env.root(` site in `types/infer*`, `types/kinds.rs`, `types/env.rs` that relates a
   value to another type switches to `root_applied`: at least the join (`infer/join.rs` ~295,
   ~773) and the operator paths (`infer.rs` ~4190-4220, where `xs == [1]` is E0250 plus
   E0200 today). A site that only asks whether the root is a primitive may stay. The builder
   lists each site's disposition in its report.
3. The `.of` fix of E0700 (`infer/interval.rs` ~1423) names the refinement without its type
   arguments: `Few.of(ys)`, not `Few<Int>.of(ys)`, which does not parse.
4. `bounds` (`types/refine_decl.rs`): take the root with `root_applied`, so a chain over a
   generic refinement has a root in the declaration's own parameters (`type B<T> = A<T> in
   …`), and an instance has a concrete one (`type B = A<Int> in …` types at `List<Int>`).
   `unlisted_bounds` stops returning early on `Ty::Param`; it still does on `Ty::Unknown`.
5. The bounds go to `Untyped` with that root as annotation and are typed by the existing pass
   (`infer/bound_types.rs`) in the declaration's scope, the parameters rigid, as a generic
   body is (`fn r<T>() -> T { 1 }` is E0200 today).

## Errors and recovery

- E0200 at a bound of an unlisted form over a generic root that is not a value of the root
  for every argument (`1` in `[1]` over `List<T>`; `0` over `T`). The declaration is bad
  (IV-19): its uses report nothing.
- E0700 at a use of a generic refinement whose form proves nothing (IV-9), and at a value the
  form does not prove (`ys` at `Few<Int>`), with the fix `Few.of(ys)`.
- E0200 stays where the substituted root differs (`Few<Int>` as a `List<String>`).
- One diagnostic per root cause: no E0250 beside an E0200 for `==`.

## Spec gaps

- **SR-G2e** (amends SR-G2d's "#477" clause): the bounds of an unlisted form over a root that
  mentions the declaration's type parameters are typed once, at the declaration, with the
  parameters rigid (DOC-SPEC 4, "checked at the definition"). Only a bound that holds for
  every argument types (`[]`, `None`). The form is the declaration's, not the instance's: `type
  L<T> = T len 1..=3` is `len` over `T`, a form DOC-SPEC 12 does not list, so `L<String>` proves
  nothing and `"ab"` at it is E0700 (IV-9), though `String len` is listed.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0105-generic-refinement-to-base` | accepts | #490: `Few<Int>`, two-level `Fewer<Int>` as `List<Int>` argument, `let`, return, `if` join, `==`; `fn f() -> Few<Int> { [1, 2] }`; `fn gen<U>(xs: Few<U>) -> List<U>`; swapped `S<Int, String>` as `Result<String, Int>` |
| `check/1304-generic-refinement-base-mismatch` | rejects | E0200: `S<Int, String>` as `Result<Int, String>`; `Few<Int>` as `List<String>` |
| `check/1307-generic-refinement-unproved` | rejects | E0700: `[1, 2, 3, 4]` and `ys` at `Few<Int>` (fix `Few.of(ys)`); `[1]` at `E<Int>`; `"ab"` at `L<String>` |
| `check/0106-generic-unlisted-bounds` | accepts | SR-G2e: `List<T> in []..=[]`, `Option<T> in None..=None`, chain `B<T> = A<T> in []..=[]`, `B2 = A<Int> in [1]..=[2]` |
| `check/1308-generic-unlisted-bounds-rigid` | rejects | SR-G2e: E0200 at `[1]`/`["a"]` over `List<T>`, `Some(1)` over `Option<T>`, `0..=10` over `T`, `["a"]` over `A<Int>`; uses silent |

`check/0094-unlisted-bounds-non-primitive-root` loses its `S<T>` line, which 1308 now rejects.

## Review

- spec-reviewer (design): fix-then-ship — 6 MAJOR folded in above, cycle through a type
  argument deferred (#498), `for` over a refinement deferred (#499).
- spec-reviewer (review, 1efdeeca): fix-then-ship — 1 BLOCKER, 4 MAJOR fixed in 87c52c28; 2 MINOR fixed (cases, SR-G2e text)
- rust-reviewer (review, 1efdeeca): fix-then-ship — 1 BLOCKER (exponential substituted base, now capped at 1024 nodes; over-cap root noted on #498), 2 MAJOR fixed in 87c52c28; 2 MINOR fixed (`root` is now the applied one)
- spec-reviewer (review round 2, 87c52c28): fix-then-ship — 1 BLOCKER (a base past the node cap was silent) fixed in e055b21e as E0254 (decision IV-22j, ruling #514 approved, DOC-SPEC 12 rev 528)
- rust-reviewer (review round 2, 87c52c28): ship
