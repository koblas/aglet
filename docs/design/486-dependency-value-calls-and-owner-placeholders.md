# 486: Dependency calls through function values, and unmentioned owner parameters

**Implements:** DOC-SPEC 5 "Constants" (E0260), DOC-SPEC 6 "Type arguments" (rev 524, ruling #491).
**Pitfalls:** none new. **Status:** reviewed

Closes #486 (TL-11l) and #494 (IN-R4).

## Scope

1. **#486.** A call of a dependency member given a function value that is not a lambda literal
   calls through it, as a std call does (design 458 §9, decision TL-11k). Today
   `let limit: Int = billing.apply(step)` with `fn step(x: Int) -> Int { x + limit }` checks
   clean: a missed static cycle (INV-11).
2. **#494.** `Foo.make()` on `impl<T> Foo<T>` checks clean but `agl test` fails with "internal
   error: a generic call whose type arguments are not known". DOC-SPEC 6 now says such a `T`
   "is not a type argument of that call: nothing needs to decide it". Lowering needs some type for
   it; the ruling says a placeholder (the unit type), no diagnostic.

Out of scope: a method on a value a dependency returned (`billing.client().apply(step)`: its
callee is no `Target::Dependency` name; deferred #502); a dependency reaching package code other
than through the values it is given; E0263 through a value call (SI-6, left to evaluation); an
unmentioned owner parameter **with a bound** (ruling #501: the body can use it through the bound
or decode it, so no placeholder is safe; it stays as today).

## Design

**#486, `crates/agl-check/src/types/infer.rs`.** Today the std rule fires only when the callee
node is in `std_callees` (filled by `std_callee`, member.rs). Where a name resolves to
`Target::Dependency` (infer.rs ~3416, the only producer of `Reach::Dependency`), the node is
marked when `is_callee(n)` and the member is not upper-case (a constructor runs nothing: TL-6,
"naming a function runs nothing"), in a set `dep_callees` beside `std_callees`. The argument rule
at infer.rs ~2910 then pushes `Reach::ValueCall` at the call when the argument may hand over a
package function value **anywhere**, not only at its root: a dependency is unchecked and may call
anything it is given. One helper, `passes_fn_value`, walks the argument expression: a list, tuple,
parenthesis or constructor call (callee in `facts.ctors`: `Some(..)`, `H(..)`) recurses into its
elements or arguments, not its callee; a lambda literal counts for nothing (its body counts for
the holder); any other expression counts when its resolved type holds (`any_sub`) a `Ty::Fn` or a
`Ty::Param` not bounded by `Data` or `Json` (`fn via<F>(f: F) { billing.apply(f) }`; `F: Show`
too). A `Data`- or `Json`-bounded parameter, or one whose bounds are unknown, is taken as no
function. A record value built outside the argument (`billing.run(h)`) is deferred (#502). An associated function of a dependency type,
`billing.Handler.make(step)`, is deferred (#502).
The std rule keeps its root-only test (its signatures are known). Labelled arguments and
arguments that are calls returning a function take the same path. One `Reach::ValueCall` per call
(the set entry is removed on first use), as for std. `consts.rs` maps `ValueCall` to the hub already; `api/graph.rs` to `VALUE_HUB`: no change.

An unresolved or erroneous callee is not a dependency, so it adds no reach (no E0260 on top of
the error that caused it).

**#494, `crates/agl-check/src/types/infer/undecided.rs`.** `static_site` already records the
owner parameters a static call never mentions in `site.unused`, and `undecided_site` skips them
for E0210. At the start of `undecided_calls`, before both passes, each site's free variables in
an `unused` parameter's argument are bound to `Ty::Unit` **when that parameter has no bound**.
A bounded one is left as today (ruling #501). The binding is in the inference table, not in
lowering: `facts.targs`, instance reach and decode reach then see `()` rather than an unknown
type; with no bound, the body can neither dispatch on nor decode the parameter, so no reach
changes. Bound checks (`check_bound_uses`) run before `undecided_calls`, and the placeholder is
exempt from them in any case. The facts' `targs` then carry `Unit`,
lowering's `mono::instance` sees a concrete argument, and one instance per callee is built. The
variable is fresh for that call and occurs in no parameter, result or receiver, so the binding
reaches nothing else. A call taken as a value (`let f = Foo.make`) goes through the same
`static_site`, so it is covered. Std owners (`Seq.range`'s `T`) take the same path.

## Errors and recovery

No new diagnostic. #486 adds E0260 where a cycle runs through a dependency call; it is reported
once, at the constant that closes the cycle, by the existing graph. #494 removes an internal
error; E0210 for a function's own unmentioned parameter (`Foo.z()` with `fn z<U: Data>() -> Int`)
stays, naming `U` only.

## Spec gaps

- **TL-11l (new row).** Does a dependency call given a function value call through it? Yes:
  a dependency is unchecked, "so anything" (the `Reach::Dependency` contract); it may call what it
  is given, as std may. Lambda literal arguments are left out as for std: their body already
  counts for the holder. A constructor of a dependency type runs nothing and is not one. Any argument whose
  type holds a function counts, not only a function at its root. Amends TL-11k ("a std call").
- **T-9f (new row).** Which type fills an owner parameter a static call never mentions? `()`,
  per ruling #491, bound in inference, for a parameter with no bound: the body can neither
  dispatch on it nor decode it, so nothing depends on the choice. A bounded one waits on ruling
  #501. Amends T-9d (the clause leaving package owners to #491).

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/1304-dependency-value-call-cycle` | rejects, E0260 | TL-11l: `billing.apply(step)` directly in the initializer |
| `check/1308-…-in-function-body`, `1309-…-labelled-argument`, `1310-…-in-list`, `1311-…-returned-function` , `1312-…-through-type-parameter`, `1313-…-in-record`, `1314-…-through-interface-bound` | reject, E0260 | TL-11l: one form each (one case per cycle: cycles through the value-call hub share one SCC, so one case reports once) |
| `check/0105-dependency-value-call-no-cycle` | accepts | TL-11l: a lambda literal argument (also inside a list, `Some(..)` and a tuple), an argument holding no function (`billing.apply(1)`) while a function reading its constant is taken, a non-cycling function value, a dependency constructor given a function |
| `check/1307-undecided-own-type-argument-of-owner-call` | rejects, E0210 | T-9f: `Foo.z()` names `U`, never the owner's `T` |
| `test/0070-unmentioned-owner-type-parameter` | accepts, runs | T-9f: `Foo.make()` (also as a constant's initializer), `Foo.mk(3)`, `Foo.make` taken, a std owner's static call (`Seq.range`) |

## Review

- spec-reviewer (design): fix-then-ship — 5 MAJOR: bounded owner parameter split to ruling #501; constructors excluded; nested function values counted; method on a dependency's value deferred (#502); cases added. 3 MINOR taken (placeholder site recorded, std owner in the test, `Bar<T: Show>` dropped).
- spec-reviewer (review, 4ed55a3e): fix-then-ship — 3 MAJOR: nested lambdas and unbounded type parameters fixed in c2ca56c3; `billing.Handler.make(step)` deferred (#502). 1 MINOR fixed.
- rust-reviewer (review, 4ed55a3e): fix-then-ship — 2 MAJOR (nested lambda, non-function test gap) fixed in c2ca56c3; 2 MINOR fixed, 1 left (one callee map for std and dependency: a third callee kind would add a third set).
- spec-reviewer (round 2, c2ca56c3): 2 MAJOR — an interface-bounded type parameter now counts (only `Data`/`Json` rule out a function, `check/1314`); a record value not built in the argument deferred (#502).
- rust-reviewer (round 2, c2ca56c3): 1 MAJOR — quadratic `node_tys` scan per leaf replaced by a node index.
