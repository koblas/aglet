# 502: dependency value-call reach through methods and types; bounded unmentioned owner parameters

**Implements:** DOC-SPEC 5 "Constants" (E0260, static reach), DOC-SPEC 6 "Type arguments" (rev 528,
E0210). **Issues:** #502 (TL-11m), #516 (T-9g). **Status:** built

## Scope

1. **#502.** Design 486 made a dependency member *named by path* (`billing.apply(step)`) given a
   function value a value call for E0260. This slice makes every call whose callee has no
   signature (its type is `Unknown`: a method on a value a dependency gave, however that value
   flowed: result, field, local, constant, parameter, lambda parameter, join, pattern) a value
   call in the same way, except a constructor. On the argument side it adds a dependency
   constructor's arguments (`billing.apply(billing.Handler(step))`), and a package record or enum value whose fields hold a function
   (`let h = H(step)`, `billing.run(h)`).
2. **#516.** A bounded owner type parameter a static call's signature never mentions is a type
   argument nothing can decide: E0210 at the call, and at the path when the function is taken as a
   value.


## Design

**Untyped callees, `infer.rs` `arg_reach`.** A provenance set (which values came from a
dependency) is not closed under value flow: every result, field, join, binding form and lambda
parameter would need a rule, and a missed one is a silently missed cycle (INV-11). The rule is
inverted instead. `arg_reach` already computes `untyped` for a callee: not item-reached, type
shallow `Unknown`. Such a callee joins `dep_callees` (one `Reach::ValueCall` per call, through
`passes_fn_value`) unless it is a constructor: its last name segment is upper-case
(`billing.Handler(..)`, `billing.Handler.Variant(..)`; TL-6). A probe of this rule against the
suite changed one accepting case only, through a constructor, which the exception removes.

`Unknown` also comes from errors. The edges this slice adds (untyped callee) are pushed as a distinct `Reach::OpenValueCall`, which `consts.rs` maps to the hub only
when the package has **no error that can leave a value `Unknown`**: every error-severity
diagnostic the name and type passes emit before `consts::check` counts except E0010 (not
canonical), which changes no type. Gating per package, not per item, closes `fn mk() -> missing.Client`, then
`mk().apply(step)` elsewhere (`check/1330`). The cost: a real cycle through an untyped callee is
reported once the other errors are fixed. Design 486's path-named dependency calls stay
`Reach::ValueCall`, ungated.

**`passes_fn_value`.** Recurses into the arguments of a call whose callee is in `facts.ctors` or is
an untyped constructor (upper-case last segment, type `Unknown`). Its type test (`holds`) also
counts a package nominal type (`Ty::Named` of a package record or enum) when a field or variant
payload type, substituted with its type arguments, holds a function; each nominal head is visited
once per walk (`Node` with `Option<Node>` terminates). An untyped argument does **not** count:
`billing.size(billing.client())` hands over no package function, and counting every dependency
value would make any constant built from one cycle with every function taken as a value. A
dependency-built value that holds a function (`let h = billing.Handler(step)`, then
`billing.apply(h)`) is therefore deferred (#524). Std nominal types keep today's reading.

**#516, `infer/undecided.rs`.** `undecided_site` today skips every `site.unused` parameter.
`unused_placeholders` has already bound the unbounded ones to `()`, so the skip now applies only
to a parameter whose bounds are unknown (a bad bound, already reported: quiet). A bounded unused
parameter is checked like any other: still free → named in the site's E0210. Message: each parameter keeps its own remedy, one diagnostic per call, no fix.
Unused owner parameters only: ``cannot infer type argument `T` of `Bar.get`: the signature never
mentions it, so no call can decide it (a path takes no type arguments)`` (plural: "type arguments
`T` and `V` … mentions them"). Mixed with the function's own (`Bar.pick()`): ``cannot infer type
arguments `T` and `U` of `Bar.pick`: the signature never mentions `T`, so no call can decide it;
write `U`, as in `Bar.pick<…>(…)` ``. An unbounded unused parameter is never named (it is `()`).
Span as T-9d: the callee path (`Bar.get`), or the path taken as a value.

## Errors and recovery

- E0260 through an `OpenValueCall` edge only in a package with no type-affecting error: an
  unresolved name (`missing.client().apply(step)`, `check/1323`) or annotation (`check/1330`) is
  E0199 alone, with no E0260 behind it.
- E0210 binds the variable to `Unknown` after reporting, as today: no E0200 cascade, and lowering
  never sees an unknown type argument, so `agl test` no longer hits the internal error.
- A bad bound keeps the parameter quiet (root cause already reported).

## Spec gaps

- **TL-11m.** Which unchecked callees call a function value they are given: every non-constructor
  callee with no signature; gated off while the
  package has a type-affecting error. Keeps INV-11 (no missed static cycle in an error-free
  package) and one diagnostic per root cause.
- **TL-11m (record).** A package nominal value's fields count: the dependency gets the value and
  may read and call any field.
- **T-9g.** Taken as a value, the same parameter is undecided: E0210 at the path (DOC-SPEC 6 says
  "the call"; a value of the function would need the same argument to run). Amends T-9f, and T-9d's clause that an owner's type parameter is not reported.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/1316-unmentioned-bounded-owner-parameter` | rejects E0210 ×3 | T-9g at a call; mixed owner+own message; `Data`-only bound; bounded+unbounded names only the bounded one |
| `check/1331-unmentioned-owner-parameter-bad-bound` | rejects E0199 only | bad bound stays quiet |
| `check/1317-unmentioned-bounded-owner-parameter-value` | rejects E0210 | T-9g taken as a value |
| `test/0072-bounded-owner-parameter-mentioned` | accepts, runs | bounded owner param decided by argument or receiver |
| `test/0070-unmentioned-owner-type-parameter` | accepts, runs | unbounded still `()` (T-9f, unchanged) |
| `check/1318-dependency-value-call-cycle-through-method` | rejects E0260 | method on a dependency's result |
| `check/1319-dependency-value-call-cycle-through-associated-function` | rejects E0260 | `billing.Handler.make(step)` |
| `check/1320-dependency-value-call-cycle-in-dependency-constructor` | rejects E0260 | `billing.Handler(step)` inside a dependency call |
| `check/1321-dependency-value-call-cycle-through-local` | rejects E0260 | local holding a dependency's result |
| `check/1324-dependency-value-call-cycle-through-constant` | rejects E0260 | constant of a dependency type |
| `check/1325-dependency-value-call-cycle-through-parameter` | rejects E0260 | parameter of a dependency type |
| `check/1326-dependency-value-call-cycle-through-function-result` | rejects E0260 | package function returning a dependency type |
| `check/1327-dependency-value-call-cycle-through-record-field` | rejects E0260 | record field of a dependency type |
| `check/1328-dependency-value-call-cycle-through-lambda-parameter` | rejects E0260 | lambda parameter a dependency fills |
| `check/1332-dependency-value-call-cycle-in-generic-record` | rejects E0260 | `Box<T>` field substitution |
| `check/1333-dependency-value-call-cycle-through-deep-record-chain` | rejects E0260 | a 130-type chain is walked to its end |
| `check/0108-dependency-value-call-deep-record-chain-no-function` | accepts | a 130-type chain holding no function |
| `check/1334-dependency-value-call-cycle-through-enum-payload` | rejects E0260 | enum payload walk |
| `check/1335-dependency-value-call-cycle-through-tuple` | rejects E0260 | tuple arm |
| `check/1336-dependency-value-call-cycle-through-constructed-receiver` | rejects E0260 | receiver walked as an argument |
| `check/1337-dependency-value-call-cycle-not-canonical` | rejects E0010 + E0260 | E0010 does not close the gate |
| `check/1329-unmentioned-bounded-owner-parameters-plural` | rejects E0210 ×2 | plural and plural-mixed messages |
| `check/1330-dependency-value-call-error-elsewhere` | rejects E0199 only | package-error gate across items |
| `check/1322-dependency-value-call-cycle-in-record-value` | rejects E0260 | `let h = H(step)`, `billing.run(h)` |
| `check/1323-dependency-value-call-erroneous-callee` | rejects E0199 only | no E0260 behind an unresolved callee |
| `check/0107-dependency-value-call-reach-no-cycle` | accepts | no-function arguments, lambdas, ctor with no function, `Box(1)`, recursive `Node` terminates, a dependency value as an argument (`billing.size(billing.client())`) |

## Review

- spec-reviewer (design, fa61b51d): fix-then-ship — 6 MAJOR (provenance not closed under flow; dependency-built value; 1321 one SCC; mixed E0210 remedy; missing cases) fixed by inverting the rule at 01ddb137
- spec-reviewer (design round 2, 01ddb137): fix-then-ship — 1 MAJOR (untyped argument over-counts) fixed by dropping it; that form deferred (#524)
- spec-reviewer (review, b1bd9d85): fix-then-ship — 3 MAJOR fixed in 9c55b846 (receiver walk, E0010 pin, enum pin); 1 pre-existing MAJOR deferred (#528); 3 MINOR fixed
- rust-reviewer (review, b1bd9d85): fix-then-ship — 3 MAJOR fixed in 9c55b846 (depth cap, tuple/enum pins, mixed-branch unit tests); 2 MINOR fixed, 1 deferred (#529)
- spec-reviewer (review round 2, 9c55b846): fix-then-ship — 1 MAJOR (depth cap answered true for a chain holding no function) fixed by a worklist walk with no depth cap; 1 MAJOR (TL-11m row) already fixed in c60bc196
