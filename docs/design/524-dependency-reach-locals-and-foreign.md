# 524: dependency reach through locals, and E0263 through a dependency value call

**Implements:** DOC-SPEC 5 "Constants" (E0260, E0263; rev 528, unchanged at 529). **Issues:** #524
(TL-11n), #528 (TL-11o), #529 (perf). **Pitfalls:** IMP on INV-11 (no missed static cycle).
**Status:** built

## Scope

1. **#524.** An untyped local whose initializer may hand over a package function value counts as
   handing one over: `let h = billing.Handler(step)`, then `billing.apply(h)` reaches the hub
   (E0260 when `step` reads the constant). A dependency value in general still does not:
   `let c = billing.client()`, `billing.size(c)` stays clean.
2. **#528.** E0263 follows a dependency value call (`billing.apply(step)`,
   `billing.client().apply(step)`) into every function taken as a value, as E0260's hub does. A
   call through a package function value (`f(1)`) and a std call given a function stay left to
   evaluation, as today (`check/1441-foreign-constant-value` unchanged).
3. **#529.** Cache `holds_fn_value`'s answer per package nominal head with no type arguments.

## Design

**#524, `infer.rs` `passes_fn_value`, `_` arm.** When the expression's type holds no function value
and holds an `Unknown` (shallow for a field receiver; anywhere in the type for a local, so
`let hs = [billing.Handler(step)]` counts), the walk follows where the value came from, by local flow:
- a `NameExpr` naming a local (`res.locals`) bound by a plain `BindPat` directly under a
  `LetStmt` (annotated or not: `let h: billing.Handler = …` is `Unknown` too), or by a `VarStmt`:
  push its initializer, and for a `var` every assignment's right side to that local (E0160 rules
  out shadowing, so one local id is one variable). Order does not matter: a later assignment in
  a loop counts;
- a field access on an untyped receiver (`billing.Handler(step).inner`): push the receiver;
- a field write `h.cb = step` counts as a value assigned to `h`.

A reach found only by following a local is pushed as `Reach::OpenValueCall`, under TL-11m's
package-error gate: the error-site filter sees only the dependency call's span, not the local's
value (`let h = Missing(step)`, `check/1355`). A gated reach does not stop a later argument of the
same dependency call handing a function directly from adding the ungated one (`check/1359`).

The existing arms then judge what was pushed: a constructor's arguments (`billing.Handler(step)` →
`step`), a list or tuple, another such local (`let g = h`). A seen set on local ids ends the walk. A dependency call judged before a later `var` assignment is typed is judged again at the end of the walk (`late_open_calls`).
The id → binding-node map and the id → assigned-values map are built once per unit, lazily, by one
pass over `res.binds` and the unit's assignments; nothing is added to `drive` or
`close_arg_joins`.

Only constructors need this. An untyped non-constructor call given a function value
(`let h = billing.wrap(step)`) is itself an `open_call` that already reaches the hub from the same
holder, so `h` adds nothing.

Not followed, deferred to #541, each with its example:
value tails of `if`, `match` and blocks (`billing.apply(if c { billing.Handler(step) } else {
… })`); a destructuring `let` (`let (h, n) = (billing.Handler(step), 1)`); `match`, `if let`,
`while let` and `for` binders; a module-level constant built by a dependency constructor
(`let h: billing.Handler = billing.Handler(step)`, then `billing.apply(h)` in another item: the
same flow across items); a `mut` parameter filled by a callee (`fill(mut h)` with
`fn fill(h: mut billing.Client) { h = billing.Handler(step) }`).

**#528, the marker.** `open_call` pushes `Reach::ValueCall` for a dependency member named by path;
the same variant comes from a std call given a function and from a call through a function value.
A new `Reach::DependencyValueCall`, ungated like `ValueCall` (design 502), takes the dependency
case. It maps to the hub wherever `ValueCall` does: `consts.rs` `edges`, `api/graph.rs`, the
`api_only` list. `agl api` output does not change.

**#528, `consts.rs`.** `edges` also returns, per node, the spans of its `DependencyValueCall` and
gated `OpenValueCall` edges (`opaque`). `foreign_reach`:
- the hub is seeded as reached, with `next` set, once any of its out-edges (the taken functions)
  is reached, a taken foreign function included;
- back from the hub, only a node with an `opaque` span is reached, `next = (hub, that span)`;
- a constant's first leading reference may be the hub when it is one of its `opaque` spans;
- the printed path skips the hub, as `report` does; the related span stays "the call that leads
  to foreign code", at the dependency call.

Message, the hub in the path: ``the constant `applied` is evaluated at compile time, where no
foreign code runs: its initializer hands a function value to a dependency, which may call `step`,
which calls the foreign function `bound` `` (a taken foreign function: "… which may call the
foreign function `bound`"; through a function: "its initializer calls `run`, which hands a
function value to a dependency, which may call `step`, …"). Names unqualified, as the static
E0263 in `check/1440`. Related span: the constant's first reference on the way, as in `check/1440` (the whole dependency call when it is in the initializer).
The module doc's "not a function value" sentence names the exception.

**Consequence (TL-11o), as #528 asks.** The hub is every function taken as a value anywhere, so a
constant handing a pure function to a dependency is E0263 when some other function taken as a
value reaches foreign code (`check/1369`), as E0260 does under TL-11l. Narrowing to the functions
named in the call's arguments cannot see a function a record field or type parameter carries.

**Gap kept (deferred).** A package value call stays the evaluator's, and the evaluator stops at
dependency code: `fn g() { billing.apply(step) }` handed to `fn apply(f) { f(1) }` by
`let c = apply(g)` is not E0263. Deferred, #541.

**#529.** A `RefCell<HashMap<(usize, Rc<str>), bool>>` beside the walk. In `passes_fn_value`, a
resolved type `Named(Pkg, [])` reads the cache, else walks and stores. Inside a walk, such a head
with a cached answer returns `true` or is skipped. With no type arguments the answer depends on no
holder's parameters. `Fixes #529` if the cache lives across the function bodies of a unit (the
measured case); else `Part of #529`.

## Errors and recovery

No new diagnostic code. `OpenValueCall`'s package-error gate (TL-11m) applies to E0263 too: no
E0263 behind an unresolved callee. One E0263 per constant; the evaluator meets no foreign call in
a dependency call, so no second report.

## Spec gaps

- **TL-11n.** Local flow: an untyped local counts for what its initializer and, for a `var`, its
  assignments hand over; a field of an untyped value for its receiver.
- **TL-11o.** E0263 through a dependency value call reaches every function taken as a value (the
  hub), as E0260 does (TL-11l), with its over-approximation (`check/1369`); a package value call
  stays the evaluator's, which misses a dependency call behind it (deferred).

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/1367-dependency-value-call-cycle-through-local-constructor` | rejects E0260 | `let h = billing.Handler(step)`, `billing.apply(h)` |
| `check/1373-dependency-value-call-cycle-through-local-copy` | rejects E0260 | `let g = h`, a list, a method call |
| `check/1374-dependency-value-call-cycle-through-var-assigned-later` | rejects E0260 | `var` assigned after its use in a loop |
| `check/1375-dependency-value-call-cycle-through-annotated-local` | rejects E0260 | annotated `let h: billing.Handler` |
| `check/1354-dependency-value-call-cycle-through-constructed-field` | rejects E0260 | field of a constructed value |
| `check/1355-dependency-value-call-erroneous-local-value` | rejects E0199 only | a local given `Missing(step)`, by `let` and by `var` assignment: a reach through a local is gated |
| `check/1356-dependency-value-call-cycle-through-local-list` | rejects E0260 | `let hs = [billing.Handler(step)]`: a local whose type holds `Unknown` below the top |
| `check/1357-dependency-value-call-cycle-through-field-write` | rejects E0260 | `h.cb = step` on a `var` a dependency gave |
| `check/1358-dependency-value-call-cycle-through-late-receiver` | rejects E0260 | `h.apply(1)` before `h = billing.Handler(step)` in a loop: a receiver judged late |
| `check/0118-dependency-value-call-local-dependency-value-no-cycle` | accepts | `let c = billing.client()`, `billing.size(c)`, a constructor given no function; a `var` given only dependency values and itself; a function reading the constant taken elsewhere |
| `check/1368-foreign-constant-through-dependency-value-call` | rejects E0263 ×7 (`bound` is taken, so the first three name it directly) | `billing.apply(step)`; `billing.client().apply(step)`; `billing.apply(bound)`; through a function the constant calls; through a local built by a constructor; through a `var` assigned after its use in a loop; through a field written on a local |
| `check/0119-foreign-dependency-value-call-pure` | accepts | pure function handed to `billing`; foreign-calling function called, never taken |
| `check/0117-foreign-function-in-dependency-constructor-constant` | accepts | `pub let h: billing.Handler = billing.Handler(compress)`: a constructor runs nothing |
| `check/1369-foreign-constant-through-dependency-value-call-hub` | rejects E0263 | TL-11o hub consequence: pure `double` handed over while `compress` is taken elsewhere |
| `check/1372-foreign-constant-dependency-value-call-error-elsewhere` | rejects E0199 + E0263 | error gate: `mk().apply(step)` no E0263, path-named `billing.apply(step)` still E0263 |
| `check/1359-foreign-constant-dependency-value-call-local-then-direct` | rejects E0199 + E0263 ×2 | a direct hand-over stays ungated when a gated local argument comes first |
| `check/1441-foreign-constant-value` | rejects E0263 (unchanged) | package value call stays the evaluator's |

## Review

- spec-reviewer (design, 49618bf0): fix-then-ship — 5 MAJOR (var reassignment, field receiver, error-gate case, coverage pins, hub consequence) folded in at ea482c4d; package-value-call gap and other forms deferred (#541)
- spec-reviewer (review, 3528c296): fix-then-ship — 3 MAJOR (erroneous local value, list-typed local, field write) fixed in 02d5987e; 3 MINOR fixed (records, coverage)
- rust-reviewer (review, 3528c296): fix-then-ship — 1 MAJOR (field write) fixed in 02d5987e; 3 MINOR fixed (per-local memo, cut-path verb, enum); `mut`-parameter fill deferred (#541)
- spec-reviewer (review round 2, 0df19f43): fix-then-ship — 1 MAJOR (a followed local argument first withheld the ungated reach) fixed after round 2, pinned by `check/1359`
