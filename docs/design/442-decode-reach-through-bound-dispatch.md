# 442: decode reach through an impl reached by interface dispatch

**Implements:** DOC-SPEC 5 (constants, E0260 reach), 13 (`decode` checks the refinement).
**Pitfalls:** none specific. **Status:** built

Follows designs 420 and the instance reach of decision TL-11e. Closes #442 (TL-11j).

## Scope

A call through an interface bound, `h.load()` with `H: Loader` or `H.make()` with `H: Maker`, dispatches to
each package impl of `Loader`. Today the dispatch edge (`Reach::Method` → `api::graph::methods_of`)
carries no type arguments, so in

```agl
impl<T: Json> Loader for Holder<T> { fn load(self) -> Int { … json.decode<T>(…) … } }
fn via<H: Loader>(h: H) -> Int { h.load() }
let cap: Int = via(Holder(no_box()))   // Holder<Box>, Box { c: Capped }, Capped = Int in 0..=cap
```

no E0260 is reported: the instance `via<H = Holder<Box>>` never reaches `load` with `T = Box`.
This slice carries `H`'s argument through the dispatch and instantiates the impl's parameters
for each impl method it reaches, as a `Reach::Instance` does. No new diagnostic; E0260 gains
the cycles it missed.

Out of scope: dispatch on a receiver that is not a bare type parameter (an undecided type),
which keeps today's untyped `Reach::Method` edge; implicit dispatch (an operator on `H: Add`, an
interpolation of `H: Show`), which TL-6 leaves unfollowed for E0260 and this slice does too.

## Design

**Inference (`types/infer.rs`, `infer/member.rs`).** `bound_call` and `param_member`, when the
receiver type is `Ty::Param(p)`, push one more reach site beside `Reach::Method`:
`Reach::BoundDispatch { param: p, iface, member, taken }`, `taken` settled after the walk as
`Reach::Instance`'s is (the member named as a value, `H.make`, not called), only once the call is known good (after the
E0199 returns), so a bad call adds no reach. It is read by `agl check` (`api_only` is
false) and skipped by `api::graph` (it adds no edge there; `Reach::Method` still does).

**Reach graph (`types/consts.rs`).**

- `D(f)`: per node, the set of `(p, iface, member, taken)` its own body dispatches on, seeded from
  `BoundDispatch` sites.
- `Instance` keeps each argument's settled type (`InstanceArg.ty`) beside its decode facts.
- A new pass, `dispatch_instances`, runs before `grow_decodes` as a worklist over the instances.
  For instance `i` of `g` in `f`, and each `(p, iface, member)` in `D(g)` with `i`'s argument `A`
  for `p`:
  - `A` is `Ty::Param(q)` (a parameter of `f`): add `(q, iface, member, i.taken || taken)` to `D(f)`, and revisit
    the instances whose callee is `f`.
  - otherwise, `env.impl_for(A, iface)` (refinement base and blanket impls as member lookup
    takes them); when it has `member` as an impl method `k`, bind the impl's own parameters by
    matching its target against the type the impl was found for (`A`, or the refinement base
    `impl_for` fell back to: `Few = List<Box> len 0..=3` binds `T = Box`) (`env::fit`, made to record the `ParamId` of each
    `Ty::Param(p)` with `p.owner == imp` it meets in the lowered target, not an index: that is
    the same `ParamId` a `DecodeParam` in the impl's methods holds, so `P(k)` matches it), and add a
    synthetic `Instance { from: f, callee: k, span: i.span, taken: i.taken || taken, args }`, each arg
    from `decode_refines` of its bound type. Synthetic instances enter the same worklist, so an
    impl method that itself dispatches on its impl's parameter (`impl<T: Loader> Loader for
    Wrap<T>`) chains.
  - No impl applies (a dependency's type, `Unknown`, a variable): nothing; `Reach::Open` already
    covers a dependency's code.
- Synthetic instances are deduplicated on `(from, callee, arg types, taken)`, so an instance both
  named as a value and called keeps its called form (a taken one reaches only through the hub);
  the first span seen per key is kept.
- Real instances (TL-11e, TL-11h) enter the worklist too: an inherent or blanket impl method
  reached by inference (`Bag<Holder<Box>>.go()`, `h.twice()` through `impl<X: Loader> Twice for
  X`) dispatches on the impl's parameter, and the `ParamId` its instance records is the one
  `fit` records and `BoundDispatch` holds (owner = the `ImplDecl` node). Termination: every bound
  type is a subterm of an instance's argument, and `D` only grows within each node's parameters,
  so both sets are finite.
- `grow_decodes` and `instance_edges` then run unchanged over real and synthetic instances: a
  decode of `T` in `load` puts `T` in `P(load)`, and the synthetic instance in `f` reaches the
  refinements of `T`'s argument, or adds `f`'s own parameters to `P(f)` when the argument holds
  them.

Precision: only the impl's own parameter is decoded, never the whole receiver type, so a
refinement in `Holder`'s own fields is not reached by a `load` that decodes only `T`.

## Errors and recovery

E0260 only, at the constant, with the message and related span TL-11e instances already give
(the edge runs from the node naming the generic instance, at that span). A site inside an error
span is skipped as today. No panics: every lookup is `get`/`Option`.

## Spec gaps

None new beyond TL-11j. DOC-SPEC 5 asks for the reach statically; TL-11h stopped at interface bounds (#442).
New row **TL-11j** amends TL-11h: a call through an interface bound on a type parameter fixes the
dispatched impl's parameters per instance of the holder, by matching the impl's target against
the parameter's argument; an impl's parameter decoded through such a call reaches the argument's
refinements. Implicit dispatch stays unfollowed (TL-6).

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/1287-decode-impl-dispatch-cycle` | rejects E0260 ×11 | #442's program (`via(Holder(no_box()))`); an associated function `H.make()` of the bound; a chain through a second generic passing `H` on; a nested impl dispatching on its own parameter (`Wrap<Holder<Box>>`); an argument holding the caller's own parameter (`via(Holder(item))` in `hold<U>`); a taken instance called through a function value; one instance both taken and called; an impl for a refinement's base (`Few = List<Box> len 0..=3`); an inherent generic impl's method dispatching on its parameter; a blanket impl's method; an impl method passing its parameter to `via`, filled by the caller's parameter. Each its own constant, refinement and record |
| `check/1288-decode-impl-method-cycle` | rejects E0260 ×2, green before and after | the forms that already report it: a non-generic impl decoding a concrete type, reached through the bound; the generic call `h.load()` on `Holder<U>` |
| `check/1289-decode-dispatch-assoc-method` | rejects E0199 alone | `H.load(h)` with a generic impl decoding `T`, reached by a constant: no E0260 |
| `check/1291-decode-dispatch-lifted-taken-called` | rejects E0260 ×1 | `via` named as a value at the caller's own parameter (`let f: fn(U) -> Int = via` in `lift_call<U>`), then called through it: the lifted `D` entry is taken and reaches through the value-call hub. Its own package: every taken reach shares the hub's set, which 1287's `through()` already reports |
| `check/1292-decode-dispatch-assoc-taken-called` | rejects E0260 ×1 | `H.make` named as a value, then called through it (`return m()`): a taken `BoundDispatch` reaches through the hub. Own package, as 1291 |
| `check/0093-decode-impl-dispatch-taken` | accepts | an instance of `via` named as a value and never called through a function value: the synthetic instance keeps `taken`; the same at the caller's own parameter (`lift<U>`), and one generic function further up (`up<H>` calling `names_via<H>`): the lifted `D` entry stays taken; `H.make` named as a value, never called: the `BoundDispatch` is taken |
| `check/0092-decode-impl-dispatch-reach` | accepts | `via(Holder(…))` whose argument has no refinement reading a reaching constant; `Holder`'s own `Option<HoldCapped>` field (set to `None`) that `load` does not decode; another instance of `via` at `Other<OtherBox>` that no constant reaches; `pass_on<U>` passing `Holder(item)` on at `Plain` (its instance at `PassBox` reached by no constant); `via(few_plain())` through `impl<T: Json> Loader for List<T>` at `FewPlain = List<Plain> len 0..=3` |

## Review

- spec-reviewer (design, uncommitted): fix-then-ship — 4 MAJOR (dedup key, refinement base, real-instance and impl-param-passed cases) and 2 MINOR folded into the note and cases
- spec-reviewer (review, 237eeb89): fix-then-ship — 2 MAJOR (taken lost on a lifted dispatch and on a named `H.make`) fixed in 8f54d527; 2 MINOR fixed (0092 forms), 1 deferred (#460, older taken gap in `grow_decodes`)
- rust-reviewer (review, 237eeb89): ship — 3 MINOR: dispatch_instances unit test added in 8f54d527; taken lift fixed with the MAJOR; untested defensive branches in `dispatched` accepted
- spec-reviewer (review round 2, 87931ceb): ship
