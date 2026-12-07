# 068: Generic arguments, union member choice and cycles through a bound call

**Implements:** DOC-SPEC 6 ("Type arguments", "Checked at the definition"), 10 (rule 6), 4
(error unions). **Issues:** #43 (GN-27), #44 (GN-11), #143 (DI-5), #145 (DI-3b). **Status:** built

## Scope

Probed on `main` (d7d0e8c) before writing:

- **#43 GN-27.** E0440 for a bound's argument (`T: Conv<Io>`) is built and pinned
  (`check/1143`). Missing: a resource given as a bound's interface argument. `T: Conv<Src>`,
  `T: Conv<Plain>`, `T: Conv<Option<Plain>>` pass; `T: Conv<List<Plain>>` already gives one E0422
  at the inner `List<Plain>`.
- **#44 GN-11.** Bounds (E0240), second-class arguments (E0440), a union argument (E0200) and a
  mismatch through a written argument all work at a call already. Missing: the number.
  `id<Int, Int>(1)`, `two<Int>(1, 2)`, `Box<Int, Int>(1)`, `xs.first<String>()` pass.
- **#143 DI-5.** Two fitting members give E0200 "found `Bag<_>`" where DOC-SPEC 6 names E0210.
  `Err(Box(500))` against `Box<Pct> | Box<Int>` now gives one E0200, not two, but its message
  ("expected `Box<Int> | Box<Pct>`, found `Box<Int>`") contradicts itself. `Err(Box(p))` with
  `p: Pct` already takes `Box<Pct>` on `main` (since design 061's joins); this slice pins it with a
  run.
- **#145 DI-3b.** A cycle that closes only through a bound call on a bare type parameter passes
  `check` and stops at lowering's instance limits.

Left out, each a `deferred` issue:
- the `Ord` that a std member (`sort`, `Map`, `Set`) uses at a non-parameter type adds no edge to
  the cycle graph (named in #145), and the search's limits (#324);
- the written list of an interface path call is not counted (#325);
- a resource type's `impl` header giving its parameter to an interface (#326).

## Design

**GN-27 (`capture.rs`, `written_second_class`).** A `PathType` whose parent is a bound (in any
`TypeParams`: type, interface, `impl`, function, method) or an `impl` header's interface names an
interface; `env.lower` gives no `Ty::Named` for it, which is why `written_resource` skips it.
New `iface_arg_resource(n)`: lower each written type argument; if one is a resource head, or
`Option`, `Result` or a tuple around one (`env.holds_resource == Yes`), E0422 at that argument:
"`Src` is a resource, and an interface's type argument cannot hold one: …". `Conv<List<Plain>>`
keeps its one E0422 at `List<Plain>` (a collection is not re-reported at the bound). And
`only_in_resources` counts a bound's arguments as uses of a function's type parameter, so
`fn f<S, K: Conv<S>>(b: Box<S>, k: K)` takes no resource for `S`.

**GN-11 (`infer.rs`, `explicit_type_args`).** `Callee` gains `written: Option<Vec<Ty>>`, the
variables a written list binds: `Some` from `sig_value` (functions, methods, std members) and
`ctor_value`, `Some([])` for a conversion and for a local binding of a function value, `None`
for an interface path (#325). On a count mismatch: E0200 at the `TypeArgs` node, GN-7's
shape ("`id` takes 1 type argument, and this gives 2"), no `try_unify`, and the callee's open vars
go quiet (no E0210 later). The count follows SL-8: a function or method counts its own
parameters; an associated function with none counts its owner's; a method with none takes none
(`xs.first<String>()` becomes E0200). `find_cause` keeps its own message.

**DI-5 (`infer.rs`, `member_fit`).**
1. When two members fit, `member_fit` records them (`ambiguous`), and the mismatch it would
   have caused becomes E0210 at the value: "cannot infer which member this `Bag` value is:
   `Bag<Int>` and `Bag<String>` both fit; write its type, as in `let v: Bag<Int> = …`".
2. A literal argument counts as open (DI-5 as recorded), so `Err(Box(500))` and `Err(Box(50))`
   are both that one E0210. Whether 500 fits `Pct` is not consulted: that would make member choice
   depend on a value, a new rule.
3. Already holds: `Box(p)` with `p: Pct` is `Box<Pct>`; pinned by a run.

**DI-3b (`inst_cycle.rs`).** The graph gains, per parameter node, the bound calls made on it bare
(`dispatch` with `self_ty` a bare parameter, `show_tys` and `ops` likewise), with the interface.
After the existing pass, a **symbolic search** runs from each node of every strongly connected
set of the *extended* graph (bound calls over-approximated as edges to every impl parameter of
the interface) that holds a bound call and no node of a set already reported:

- State: (node, term). The start term is the node's own parameter, the root `X`.
- A `give` edge `P → Q` with type `A` gives `Q` the term `A[P := t]`, other parameters in `A`
  replaced by `Unknown` (an opaque type, never the root).
- A bound call on `P` with interface `I`: only when `t`'s head is concrete (not a parameter, not
  `Unknown`), each package `impl I for H<…>` whose target `fit`s `t` gives its parameter `i` the
  matched part of `t`. A head that is not known yet takes no edge. (`fit` takes a nested
  `Unknown` as a wildcard, so a cycle counts when some instantiation grows.)
- An operator goes through the interface its token names (`<` `Ord`, `+` `Add`, …), not all
  four; this fixes the same over-report in the plain graph.
- **One method at a time.** An `impl`'s parameter is shared by its methods, but a copy of one
  method runs only that method's uses. Each edge and bound call records the body it sits in and,
  when it gives an `impl`'s parameter a type, the method it asks for (the callee item, or the
  dispatched member). The state carries that method; at an `impl`'s parameter only its uses are
  followed, and the path must return in the method it started in. A set the plain graph reports
  that holds an `impl`'s parameter is confirmed by the search, which removes the false E0251 for
  `b` at `Wrap<T>` calling `a` at `Wrap<Wrap<T>>`, where `a` calls nothing (on `main` before).
- Returning to the start node with a term that holds `X` and is not `X` is a cycle that grows:
  every step is structural, so substituting `X := t` repeats the path at a larger type forever.
- Bounded: term depth 16, 4,096 states per start node; past either the search stops (lowering's
  limits stay the backstop).

The weight-by-depth alternative (positive cycle in the extended graph) was rejected: it
over-reports when an impl head never matches. `impl<T: Show> Show for Pair<T> { … shown(Wrap(self))
… }` with an `impl Show for Wrap<T>` nets +1 through `Pair`'s edge, yet `Wrap<Pair<T>>` never
reaches `Pair`'s impl again.

Report: one E0251 per distinct first growing `give` edge of the cycles found, in unit and source
order, with DI-3's message: the widened graph joins unrelated cycles into one set (every `Show`
impl is reached from every `f"{x}"`), so one per set would hide all but one. A set the plain graph
reports is judged by the search when it holds an `impl`'s parameter: refuted only by a search
that visited every state, reported at the first growing use of the path found, or kept at the
plain edge when a limit cut the search short. Only reported sets are skipped as start nodes; a
path may still pass through them.

## Errors and recovery

- E0422 (bound argument): once per written argument; inner reports suppress outer.
- E0200 (count): once per `TypeArgs`; no unify, no E0210 cascade.
- E0210 (DI-5): once per value; the expected type stays, so no E0200 follows.
- E0251 (bound call): once per cycle; the existing cases' expected files are unchanged.

## Spec gaps

- **GN-27**: an interface is not `Option`, `Result`, a resource type or a function, so a resource
  as its type argument is E0422 (DOC-SPEC 6 "otherwise only by `Option` and `Result`"; 10 rule 6
  "a type argument of anything else").
- **GN-11**: too many or too few written type arguments at a call is E0200, as GN-7 for a written
  type; there are no default type arguments (DOC-SPEC 6), so a partial list is not completed by
  inference.
- **DI-5**: as above; a literal is open, an exact refinement argument decides.
- **DI-3b**: a bound call's impl is decided by the head of the type the parameter is given; a
  cycle is reported only when that head leads back with a larger type.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0280-bound-argument-resource-ok` | accepts | `T: Conv<Coin>`, `T: Conv<Option<Coin>>`, a resource type's own parameter |
| `check/1580-bound-argument-resource` | rejects | E0422 for `Conv<Src>`, `Conv<Option<Plain>>`, `Conv<(Src, Int)>` in fn, type, interface, method, `impl` params and an `impl` header; one E0422 for `Conv<List<Plain>>`; a resource for a parameter named in a bound's argument |
| `check/0281-call-type-args` | accepts | right counts: function, method own, associated fn owner's, constructor, std `map<String>`, `Seq.empty<Int>`; `Err(Bag<Int>([]))` (DI-5) |
| `check/1581-call-type-arg-count` | rejects | E0200 too many / too few at each callee kind, a function value and a conversion; no E0240 or E0210 after it; E0240, E0440, E0200 (union, mismatch) through a written list |
| `check/1176-union-member-ambiguous` | rejects | re-blessed: E0210; `Box(500)`/`Box(50)` one E0210 each |
| `test/0014-dispatch-instances` | accepts | `Box(p)` takes `Box<Pct>`, observed with `is` |
| `check/0282-bound-call-no-cycle` | accepts | `shown(self.inner)`, the `Pair`/`Wrap` case above, a same-size round, one method's call to another (directly and through a bound), `+` through `Add` only |
| `check/1582-bound-call-cycle` | rejects | #145's example; a two-function cycle through `f"{x}"` and an operator |
| `check/1177-instantiation-cycle` | rejects | unchanged |

## Review

- spec-reviewer (design, bfc9dae): fix-then-ship. 4 MAJOR fixed: the search follows one method's
  uses at a time (and confirms plain-graph sets holding an `impl`'s parameter, fixing a false
  E0251 on `main`); operators go through their token's interface; a function value and a
  conversion count their list (an interface path deferred, #325); GN-27 covers tuples and bound
  arguments as uses (the `impl` header route deferred, #326). MINORs: report rule stated (one per
  distinct first growing use, with the reason), limits and wildcard stated, decision rows listed;
  limits and std `Ord` deferred (#324). Conformance gaps filled.
- rust-reviewer (review, 052bbc3): fix-then-ship. 3 MAJOR fixed in 45ef6cb: a search a limit
  cut short no longer refutes a plain-graph cycle (ring of 20 pinned in 1582, the bound-call ring
  past the limit pinned as accepted in 0282, #324); `ambiguous` reset on each match (stale case
  pinned in 1176). MINORs fixed: `Site` replaces the clippy allows, one `shape()`, the doc
  comment, the three-fit case. Deferred: `bodies` map, shared type walks, term clones (#333).
- spec-reviewer (review, 052bbc3): fix-then-ship. 2 MAJOR fixed: a refuted plain set no longer
  hides another set's cycle from the search; a confirmed set is reported on the path found.
  MINORs: a collection inside `Option` is reported where written; constructor, prelude, sum, std
  and bound-method counts pinned in 1581; the method-bound route added to #326; the extra E0210
  after another error deferred (#333); DOC-SPEC 6's "one way" filed as ruling #331.
- spec-reviewer (review round 2, c2cc2aa): ship. Both round-1 MAJORs closed; no new BLOCKER or
  MAJOR. The bound-call ring past the limits stays open as #324.
