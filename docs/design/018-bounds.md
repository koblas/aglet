# 018: Slice 009b, bounds

**Implements:** DOC-SPEC (rev 245) 4 (Equality: "`==` and `!=` … exist for every type that
implements `Data`"), 6 (Bounds: "Inside the body, a `T` supports only what its bounds declare.
With no bound it can only be copied, stored and passed on"; Checked at the definition: "A use can
fail in one way: a type argument does not meet a bound (E0240)"; `Data`; Conditional
implementations; the operator table), 13 (E0250).
**Pitfalls:** IMP-23 (`Data` per type; a generic type has it when its arguments do; `Seq` and
function types never). **Picks up:** E0400 through a bound, MB-2, MB-5, T-15, T-23, VIS-1 (done
in 009a). **Status:** draft

## Scope

| In (009b) | Out |
| --- | --- |
| Bounds of a type parameter, `Self` of an interface included | Bounds on prelude and std types' parameters (`Map`'s keys, `json.encode`'s `T: Data`): STD-1 |
| `x.m(…)` on `x: T`, and `T.f(…)` for an associated function, through `T`'s bounds and blanket impls; E0199 for a member none declares; E0220 for two; E0400 for a `mut self` one on a frozen receiver; `T.m(x)` for a method is E0199's second spelling, as for a package type (MB-8) | |
| `<` `<=` `>` `>=` through `Ord`, `+` `-` `*` through `Add` `Sub` `Mul`, on package types and type parameters: E0200 when not implemented (T-15, T-23) | Laws (step 3) |
| `==` `!=` on a type that is not `Data`: E0250 | E0610 (`Locked` contents, step 6) |
| E0240 at a use: a type argument inferred at a generic call or constructor, one written in a type, an impl that applies only under a bound (MB-5) | A union as a type argument, and `main`'s `E: Show` (EX-4), which needs a union's `Show` (009c) |
| The number of type arguments a written type gives: E0200 (GN-7), the `impl` header's interface included (from 017) | |

## Design

- **`Env::bounds(&ParamId) -> Vec<Def>`** (`env.rs`). The owner's `TypeParams`, the parameter at
  `index`, `ast.bounds` resolved like a `PathType` in the owner's unit: a qualifier through the
  imports, else this module's types, else the prelude. `Self` of an interface (`index ==
  usize::MAX`) is bounded by that interface. A prelude parameter has none. Unresolved names drop
  out (E0199 already).
- **`Env::implements(t, iface) -> Tri`**: `t` a parameter: `iface` is among its bounds, or a
  blanket impl applies; `Data`: `is_data`; a built-in type: the table below; otherwise `impl_for`
  plus the impl's own bounds (below). `Unknown`, variables, std and foreign types give `Unknown`.
  Built in (DOC-SPEC 6 and 13): every integer and float type, `Bool` and `String` implement
  `Show`; integers, floats, `String` and `Bytes` implement `Ord`; integers and floats implement
  `Add`, `Sub` and `Mul`; the prelude error types (`Cancelled`, `Trap`) implement `Show`. A
  refinement or newtype of a package has only its own impls, plus its base's through
  `refinement_base` as lookup does now.
- **Conditional impls (MB-5).** `target_fits` becomes `fit(target, imp, t) -> Option<Subst>` and
  binds the impl's parameters. `impl_for` and `method_here` then require `implements(arg, b) !=
  No` for each bound `b` of each impl parameter. An impl that fits but fails a bound gives
  `Found::Unmet { iface, arg, bound }` from lookup.
- **`Data` (IMP-23).** `Env::is_data(t) -> Tri` reuses `holds` with `Leaf::NotData`: a function
  type, `Seq`, a resource or task, a capability or handle (`Io` … `Group`, `Sender`, `Receiver`,
  `Locked`, `Reply`), a parameter without a `Data` bound are leaves. The path guard and the
  answer cache make recursive types finite.
- **Members of `T`** (`env.member`, `infer/member.rs`). For `Ty::Param(p)`: candidates are the
  bounds that declare `name` (`iface_member` → `Fn`) and the blanket impls that apply, one per
  interface. One: its `Sig` with `Self := T` and the interface's own parameters fresh (GN-1) is
  instantiated by `sig_value`; `mut self` runs `mut_receiver` (E0400). Two or more: E0220 as for
  concrete types. None, or a field, or a law: E0199 "`T` has no method `m`: a type parameter has
  only what its bounds declare". `find_cause` stays built in (MB-12). `T.f(…)` (a `FieldExpr`
  whose base names a type parameter, today open) takes the same candidates with
  `receiver.is_none()`; a method found that way is E0199 with the receiver fix, as `type_member`
  does for package types.
- **Operators** (`infer.rs`, `bin_type`). The operand type `t` after `root`: a package named type
  or a parameter needs `implements(t, Ord|Add|Sub|Mul) != No`, else E0200 "`<` is not defined for
  `Money`: it needs `impl Ord for Money`" (for `T`: "add the bound `T: Ord`"). `==`/`!=` need
  `is_data(t) != No`, else E0250 at the operator, once per expression.
- **E0240 at uses.**
  - *Inferred arguments.* `sig_value` and `ctor_value` push `(var, ParamId, span)` for each
    bounded parameter; the function's end (`FnCx` close) resolves each var: a concrete type that
    fails `implements(·, b) == No` is E0240 at the callee, naming the parameter, the type and the
    bound; `Data` unmet is E0250 instead (GN-3). Still a variable, `Unknown` or `Never`: nothing.
    One diagnostic per (call, parameter).
  - *Written arguments.* New `types/written.rs` walks the file with the scope `kinds.rs` keeps
    (type parameters per item, `Self`), and for each `PathType` naming a package type or a
    package interface (the `impl` header slot): the number of arguments must equal the
    declaration's parameters, else E0200 at the path (GN-7: "`Box` takes 1 type argument"); then
    each argument against that parameter's bounds, E0240 at the argument. Prelude generics get
    the count check only (`List` 1, `Map` 2, `Result` 2, …). Annotations inside bodies go through
    the same walk.
  - *Conditional impls.* `Found::Unmet` at a method call is E0240 at the member: "`Pair<Crate>`
    implements `Show` only where `Crate: Show`". No E0199 follows.

## Errors and recovery

- A member of `T` that is not declared: E0199, the call is `Unknown`, its arguments are still
  typed. E0220 the same.
- E0240 and E0250 change no type: the call or comparison keeps its declared result, so nothing
  cascades from it.
- An unresolved bound drops out: the parameter has fewer members, but its E0199 on the bound is
  the root, so member errors on that parameter are suppressed when any of its bounds did not
  resolve.

## Spec gaps

| ID | Question | Reading |
| --- | --- | --- |
| GN-1 | A generic interface as a bound: `TypeParam` takes `TypePath` without arguments | The interface's own parameters are fresh variables at each use; spec defect candidate, owner user |
| GN-2 | Code for an operator on a type lacking `Ord`/`Add`/`Sub`/`Mul` | E0200 "not defined for", as T-23 does for built-in types |
| GN-3 | An unmet `Data` bound: E0240 or E0250 | E0250, the specific code; E0240 for every other interface |
| GN-4 | A member no bound declares | E0199, as for an unknown member of a closed type; MB-2 now lists type parameters as closed |
| GN-5 | Where an inferred type argument's E0240 goes | The callee's name: the call is where the argument is chosen |
| GN-7 | The wrong number of type arguments in a written type (`Box<Int, Int>`, a bare `Box` for `Box<T>`) | E0200 at the path; the type lowers to `Unknown` so nothing else follows. No code is given |
| GN-6 | Handles and capabilities in `Data` | Not `Data`: `Io`, `Clock`, `Net`, `Fs`, `Rand`, `Env`, `Proc`, `Console`, `Log`, `Group`, std `Sender`, `Receiver`, `Locked`, `Reply` |

Rows updated in place: MB-2 (type parameters closed), MB-5 (bounds checked), T-15 and T-23
(package types and parameters judged).

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/031-bounds` | Accepts | `largest<T: Ord>` with `item > b`; `x.show()` under `T: Show`; `T: Ord + Show`; `x.bump()` with `T: Bump` on a `mut` parameter; `Self` in a law; a blanket impl's method on `T`; `==` under `T: Data`, on records, sums, `()`, collections of them; `Pair<Int>` under `T: Show`; a conditional impl used where it holds; `+` on a type with `impl Add`; `T` passed where `U: Ord` and `T: Ord` |
| `check/188-member-not-in-bound` | Rejects | E0199 for `x.show()` with no bound, a field on `T`, a law name; E0220 for two bounds declaring `m`; silent when a bound did not resolve |
| `check/189-mut-self-through-bound` | Rejects | E0400 on `x.bump()` with `x: T`, `T: Bump`, `x` a read parameter and a `let` |
| `check/190-operator-needs-interface` | Rejects | E0200 for `<` on a package type without `Ord`, `+` without `Add`, `<` on `T` with no bound; E0250 for `==` on a record holding a function, on `Seq<Int>`, on `T` without `Data` |
| `check/176-bound-not-met` | Rejects | Gains: E0240 at a generic call with an inferred argument, at a constructor, in a written `Pair<Crate>` (signature and `let`), at a conditional impl's method (MB-5); E0250 for `T: Data` given a record holding a function (GN-3) |
| `check/191-type-argument-count` | Rejects | E0200 for `Box<Int, Int>`, a bare `Box` for `Box<T>`, `List<Int, Int>`, `impl Conv for Coin` with `Conv<T>`, `impl Show<Int> for Coin`; nothing else at their uses |
| `check/022-members` | Accepts | Unchanged: its generic code already conforms |
