# 061: Refinements and arithmetic bounds, and joins of generic arguments

**Implements:** DOC-SPEC 3 (Visibility, rev 475), 4 (subtyping), 6 (interfaces), 12 (refinements,
rev 478). **Issues:** #288 (IV-14, ruling #277 (c)), #296 (IV-14b, ruling (b)), #279 (RC-8b),
#282 (CV-059). **Status:** built

## Scope

- **#288.** A refinement does not implement `Add`, `Sub` or `Mul`; only its base does (DOC-SPEC 12,
  rev 475). This replaces design 058's interim E0700 at the call for those three.
- **#296.** Nor does a refinement implement any other interface with a member that returns
  `Self` (anywhere in its result) or takes `mut self` (DOC-SPEC 12, rev 478). A call that needs
  such a bound at a refinement is E0240: a generic call (`doubled(p)`) at the call, an interface
  path (`Twice.twice(p)`) at the argument. `Data`, `Json`, `Show`, `Ord` and an interface such as
  `fn steps(self) -> Int` are still implemented. This replaces the interim E0700 at the call.
- **#279.** A generic call's arguments at a type parameter that every parameter holds bare join
  as a list's elements do. Not built, after the design review: joins inside a type argument, and
  a parameter held both bare and nested. Both are in #295.
- **#282.** Conformance cases:
  - `narrow_join`'s `Var` and empty exits;
  - `outside_grown`'s function and tuple arms;
  - `bare_use`'s function and tuple arms.

  E0502 belongs to DF-12, so those cases sit in a directory of their own. DF-12 has a note
  about them in the shared folder.
- Left without a case:
  - Union arms: a union member must be a declared type, so a type parameter cannot reach one.
  - `outside_grown`'s depth cap: pinning it would pin a missed cycle.
  - `bare_use`'s `resource_head` arm: no program found changes its outcome.

  These three are in #300.

## Design

**Arithmetic bounds.**
- `bounds::is_arithmetic` names prelude `Add`, `Sub` and `Mul`. `implements_uncached` does not
  fall back from a refinement (package, prelude or std) to its base for them.
- `refined_base_of` checks the root for them, so `impl Add for Small` (`Small = Pct in …`) is still
  E0231.
- Operators root their operands before asking `implements`, so they do not change.
- `iface_yields_self` no longer counts any prelude interface, so `generic_arithmetic` adds no
  E0700 beside the E0240.
- The type variables of a call, a generic type's constructor or an interface path (`Sub.sub`)
  whose bounds include one of the three are recorded in `arith_vars` (`mark_arith`). A
  variable bound to another variable passes its flag on (`bind_var`, undone with a failed unification). A refinement's own
  `n.sub(n)` takes the root as `Self` (`builtin_method`).
  Where a value fixes one, it settles at the value's root:
  - the call's expected type (`arith_root` in `match_args`);
  - a call result expected at it, as a list element or `Some` payload is (the same pre-unify,
    which also roots a refinement result expected at an undecided literal: RC-8);
  - an argument join, which takes the root of its first value and skips the opaque logic, so
    `sub(s, b: 5)` is legal as `s - 5` is (DOC-SPEC 3);
  - a named value, which `unify_top` already roots.
- A written type argument, or a refinement inside another type, binds exactly and fails the bound
  with E0240. `kinds::unmet` names the base. An operator through a conditional `impl` names the
  failing argument (`through_iface`).

**Argument joins (`open_arg_joins`, `arg_join_expect`, `close_arg_joins`).** At `match_args`, for
each own type variable still open whose every parameter holds it bare or not at all:
- The first argument at it expects a private variable in `join_vars`. `unify_top` binds an
  unbound one exactly, so `one(p)` and `one(fifty())` are both `Pct`.
- Later arguments expect `join_expect(first)` and enter `join_kids`.
- A variable already bound to a literal's variable is not joined: its arguments get the literal's
  range check (`same(Some(500), other: Some(fifty()))` is `Option<Int>`).
- A first argument that is an `if` or `match` has no expected type, so it is the join of its own
  values. The next argument then binds the private variable to that type, so later values are
  still held to its base.
- When the argument list closes, the variable becomes `join_of(values)`, or the root of the first
  value for an arithmetic variable. `tail_value` steps through `Arg`.

## Errors and recovery

- E0240 for an arithmetic bound at a written or nested refinement: one per call.
- An argument that misses the join's base gets E0200 at itself, and the variable is `Unknown`.
- A base value beside another module's opaque refinement gets E0197 at the base value, and the
  join is the opaque type.

## Spec gaps

- **IV-14 (revised).** Rooting from a value, E0240 from a written or nested refinement. The
  expected type is applied first: with `-> Int { total_of(xs) }`, `T` settles at `Int` and
  `xs: List<Pct>` is the E0200. Other `Self`-yielding bounds are E0240 (ruling #296), and do not
  root: only `Add`, `Sub` and `Mul` compute at the base.
- **IV-14b (interim, ruling #302).** The predicate also counts a `mut` parameter whose type holds
  `Self`, and a parameter holding a function that mentions `Self` (`fn(Self) -> Int` can hand the
  caller's code a base value). A refinement's own `impl` of such an interface, one its base does
  not implement, stands: its members are checked at the refinement, so each `Self` it hands back
  is proved (`impl Halve for Tiny`, case 0162). It does not reach a refinement of it (`Zero`), and
  a second `impl` down the chain is E0231. On an interface path `Self` is the argument's type, so
  `Twice.twice(p)` at `-> Int` is E0240 where `doubled(p)` at `-> Int` is accepted.
- **RC-8b.** Arguments at a bare type parameter join like a list. A parameter that also sits
  inside another type is fixed by the first argument, because no type is covariant (#295).
- **RC-8.** An undecided literal expected beside a call returning a refinement takes the base.
  `[5, fifty()]` is `List<Int>`, as design 059 meant; it had been blessed `List<Pct>`.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0161-generic-refinement-joins` | accepts | `sub`, `twice` at `Pct`, `Natural`, `net.Port`, a `Float` refinement, an opaque `Score` with a literal; built values (`[fifty(), fifty()]`, `Some(fifty())`); joins used at `Int`; kept `Pct`; siblings at the base |
| `check/1406-refinement-not-arithmetic` | rejects E0240, E0200, E0700, E0231 | written `sub<Pct>`, `scale<Natural>`, `scale<net.Port>`; nested `List<Pct>`; expected type first; expected `List<Pct>`; conditional `impl` through an operator and a method; `zero() -> Neg`; `impl Add for Small` |
| `check/1407-generic-call-joins` | rejects E0200, E0700 | join types: both orders, a literal on either side, named and called, two parameters, a method, an arithmetic join, a nested parameter not joined, a mismatch at the later argument |
| `check/1408-opaque-generic-join` | rejects E0197 | base or literal beside `Score` in either order; `Grade` against `Score`; siblings, then a use |
| `check/1410-join-rare-exits` | rejects E0200, E0199 | `narrow_join` with a `Var` and with no values left |
| `check/1411-grown-shapes` | rejects E0251 | `outside_grown` through a function type and a tuple, with and without a bare use |
| `check/1412-take-param-shapes` | rejects E0502 | `bare_use` through a function type and a tuple |
| `check/1413-refinement-self-bounds` | rejects E0240, E0231 | `-> Self`, `mut self`, `-> Option<Self>`, `mut Self`, `fn(Self)` and `make() -> Self` bounds at `Pct` through a generic call; `Twice.twice(p)` at `Pct` and at `-> Int`; `List<Pct>`; a `String` refinement; `Zero` past `Tiny`'s own impl; a second impl down the chain |
| `check/0162-refinement-plain-bounds` | accepts | `Show`, `Ord` and `fn steps(self) -> Int` bounds at `Pct`; `doubled(p)` with `T` = `Int`; a refinement's own `impl Halve for Tiny`, through a bound, a path and a method |
| `check/1370`, `1400`, `1401` | updated | `doubled(p)` is E0240; `zero` is an E0700 leaf; `call_join`, `call_literal`, `list_literal_first` joined; inner joins point to #295 |

## Review

- spec-reviewer (design, note draft): fix-then-ship. 7 MAJOR. The early close of a join (lambdas, nested uses) was dropped: a parameter held nested is not joined. Pointwise joins inside type arguments, with their order and covariance problems (findings 1, 4, 5), went to #295. An arithmetic join reads its values at the root, so the opaque `sub(s, b: 5)` is legal. Built values root an arithmetic variable, and the precedence is recorded and pinned. The conditional-impl advice was fixed. MINOR: a `Float` refinement case was added, and the E0240 advice no longer says "call it at `Int`".
- spec-reviewer (review, 0e2aa1e): fix-then-ship. Fixed 3 MAJOR: a refinement's `n.sub(n)` and `Sub.sub(n, n)` now compute at the base; a generic type's constructor (`Acc<T: Add>`) roots; and a literal payload beside a refined call widens (`[Some(500), Some(fifty())]`), so it is never accepted unchecked. Fixed 2 MINOR: an arithmetic mismatch case, and `same(s, other: g)` in both orders.
- rust-reviewer (review, 0e2aa1e): fix-then-ship. Fixed 1 MAJOR: a nested arithmetic call such as `one(one(fifty()))` lost its flag through a variable-to-variable binding. Fixed MINORs: the misplaced doc comment, and a first `if` argument with no expected type. Left as is: the O(k²) argument scan (k is bounded by the parameter count), the name of `arg_join_expect` (its doc now says it records), and one shared rooting helper (the predicate is already shared).
- spec-reviewer (review round 2, 5b3858c): ship. No false acceptance in the delta. An aside, not a delta finding: `[500, p]` with `p: Pct` is `List<Pct>` with E0700 at `500` (a named first refinement pins the literal); either way the program is rejected. Added to #295.
- rust-reviewer (review round 2, 5b3858c): fix-then-ship. Fixed 2 MAJOR: `arith_vars` flags added by `bind_var` are now undone with `attempt` and `trial` rollbacks (`arith_log`, case 1407 `undone`); and `arg_join_expect` no longer clones an argument list's kids for every argument.
- spec-reviewer (review, ruling #296 delta, 68b0063): fix-then-ship. Fixed 5 MAJOR: E0231 down a chain of refinements with an own `impl`; an own `impl` reached through an interface path; the path's `-> Int` asymmetry recorded and pinned; the `fn(Self)` callback hole closed in the interim, with `mut Self` and own impls, and sent to ruling #302; cases for `mut Self`, `make() -> Self`, `List<Pct>` and a `String` refinement.
