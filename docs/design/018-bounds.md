# 018: Slice 009b, bounds

**Implements:** DOC-SPEC (rev 245) 4 (Equality: "`==` and `!=` … exist for every type that
implements `Data`"), 6 (Bounds: "Inside the body, a `T` supports only what its bounds declare.
With no bound it can only be copied, stored and passed on"; Checked at the definition: "A use can
fail in one way: a type argument does not meet a bound (E0240)"; `Data`; Conditional
implementations; the operator table), 13 (E0250).
**Pitfalls:** IMP-23 (`Data` per type; a generic type has it when its arguments do; `Seq` and
function types never). **Picks up:** E0400 through a bound, MB-2, MB-5, T-15, T-23, VIS-1 (done
in 009a). **Status:** reviewed

## Scope

| In (009b) | Out |
| --- | --- |
| Bounds of a type parameter, `Self` of an interface included | Bounds on prelude and std types' parameters (`Map`'s keys, `json.encode`'s `T: Data`): STD-1 |
| `x.m(…)` on `x: T`, and `T.f(…)` for an associated function, through `T`'s bounds and blanket impls; E0199 for a member none declares; E0220 for two; E0400 for a `mut self` one on a frozen receiver; `T.m(x)` for a method is E0199's second spelling, as for a package type (MB-8) | |
| `<` `<=` `>` `>=` through `Ord`, `+` `-` `*` through `Add` `Sub` `Mul`, on package types and type parameters: E0200 when not implemented (T-15, T-23) | Laws (step 3) |
| `==` `!=` on a type that is not `Data`: E0250 | E0610 (`Locked` contents, step 6) |
| E0240 at a use: a type argument inferred at a generic call or constructor, one written in a type, an impl that applies only under a bound (MB-5) | A union as a type argument, and `main`'s `E: Show` (EX-4), which needs a union's `Show` (009c) |
| The number of type arguments a written type gives: E0200 (GN-7), the `impl` header's interface included (from 017); a type parameter or a built-in type given arguments (no higher-kinded types) | Type arguments written at a call, `largest<Crate>(…)`: ignored today, count and bounds both (GN-11, deferred) |
| `{expr}` in an `f` literal needs `Show` (DOC-SPEC 1): E0240 (GN-8) | Operands still undecided at the function's end: silent, as today (GN-12) |
| `I.m(x)` and `I.f()` on a type parameter: E0240 when no bound or blanket impl gives `I`; E0199 with MB-8's fix when the short form reaches it | `Map` keys and `Set` elements `Ord` (DOC-SPEC 4): STD-1 |

## Design

- **`Env::bounds(&ParamId) -> Vec<Def>`** (`env.rs`). The owner's `TypeParams`, the parameter at
  `index`, `ast.bounds` resolved like a `PathType` in the owner's unit: a qualifier through the
  imports, else this module's types, else the prelude. `Self` of an interface (`index ==
  usize::MAX`) is bounded by that interface. A prelude parameter has none. Unresolved names drop
  out (E0199 already).
- **`Env::implements(t, iface) -> Tri`**: `t` a parameter: `iface` is among its bounds, or a
  blanket impl applies; `Data`: `is_data`; a built-in type: the table below; otherwise `impl_for`
  plus the impl's own bounds (below). `Unknown`, variables, std and foreign types give `Unknown`.
  Built in (DOC-SPEC 4, 6 and 13): `Int`, `Float` (every width of each, GN-9), `Bool`, `String`
  and `()` implement `Show`, and `Bytes` does not; integers, floats, `String` and `Bytes` implement
  `Ord`; integers and floats implement `Add`, `Sub` and `Mul`; the prelude error types
  (`Cancelled`, `Trap`) implement `Show`, while `Ordering` and `TrapKind`, sums, get none. Prelude
  containers' and tuples' `Show` is `Unknown`: not modelled, so never an error (GN-9). A union
  arm exists for 019 and is pinned there. A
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
  interface. One: its `Sig` with `Self := T` is instantiated by `sig_value`; the interface's own
  parameters stay rigid `Ty::Param`s owned by the interface, so `x.conv()` under `T: Conv` is
  not an `Int` (GN-1); `mut self` runs `mut_receiver` (E0400). Two or more: E0220 as for
  concrete types. None, or a field, or a law: E0199 "`T` has no method `m`: a type parameter has
  only what its bounds declare". `find_cause` stays built in (MB-12). `T.f(…)` (a `FieldExpr`
  whose base names a type parameter, today open) takes the same candidates with
  `receiver.is_none()`; a method found that way is E0199 with the receiver fix, as `type_member`
  does for package types. Interface paths on a parameter follow MB-8 and IP-4 with type
  parameters closed: `Rank.cmp(x, y)` under `T: Rank` is E0199 with the fix `x.cmp(y)`, and
  accepted only where E0220 forces it; `Conv.conv(x)` with no bound giving `Conv` is E0240.
  Two functions of `check/0027` flip and move to `check/1077` on purpose.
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
  the root, so member, operator (E0200, E0250) and interpolation errors on that parameter are
  suppressed when any of its bounds did not resolve. A bound naming a type, not an interface, is
  E0199 at the bound and drops out the same way.
- A written type with the wrong number of arguments lowers to `Unknown`.

## Spec gaps

| ID | Question | Reading |
| --- | --- | --- |
| GN-1 | A generic interface as a bound: `TypeParam` takes `TypePath` without arguments | The interface's own parameters stay rigid (one opaque type per interface; `T: Conv` and `U: Conv` share it); spec defect candidate, owner user |
| GN-2 | Code for an operator on a type lacking `Ord`/`Add`/`Sub`/`Mul` | E0200 "not defined for", as T-23 does for built-in types |
| GN-3 | An unmet `Data` bound: E0240 or E0250 | E0250, the specific code; E0240 for every other interface. Section 6 says a use fails "in one way (E0240)": spec defect candidate, owner user |
| GN-4 | A member no bound declares | E0199, as for an unknown member of a closed type; MB-2 now lists type parameters as closed |
| GN-5 | Where an inferred type argument's E0240 goes | The callee's name: the call is where the argument is chosen |
| GN-7 | The wrong number of type arguments in a written type (`Box<Int, Int>`, a bare `Box` for `Box<T>`) | E0200 at the path; the type lowers to `Unknown` so nothing else follows. No code is given |
| GN-8 | Code for `{x}` whose type lacks `Show` (DOC-SPEC 1 gives none) | E0240, the bound-not-met code |
| GN-9 | "`Int`, `Float`, `Bool` and `String` implement `Show`" | Every integer and float width; `()` too (section 4); `Bytes`, `Ordering`, `TrapKind` not; containers and tuples `Unknown` |
| GN-10 | Laws compare `Self` with `==` (the operator table's `a.add(b).sub(b) == a`), but `Self` bounded by its interface alone is not `Data` | `Self` in a law body is `Data` `Unknown`: no E0250. Spec defect candidate, owner user |
| GN-11 | Type arguments written at a call | Not checked yet (count or bounds); deferred, open item |
| GN-12 | An operand still a variable at the function's end | Silent, as an undecided inferred argument is |
| GN-13 | `Data` of a generic type whose parameter is unused (`Tag<fn() -> ()>` for `type Tag<T> = { id: Int }`) | Structural: `Tag`'s fields decide, so it is `Data` (IMP-23 read as "when its arguments do, as they appear") |
| GN-14 | A bound written twice, `T: Ord + Ord` (INV-8: a second spelling of `T: Ord`) | E0196 at the repeat, "write it once" |
| GN-15 | `T.m(x)` for a method `m` of a bound | E0199 as MB-8, without the safe fix (no impl item to check the rewrite against) |
| GN-16 | An annotation and a constructor in one statement naming the same failing argument (`let k: Ranked<Crate> = Ranked(c)`) | Two sites, each reported: the annotation at its argument, the call at its callee (`check/1076`) |
| GN-17 | The number of type arguments of a std type | Not checked: std generics are not modelled (STD-1) |
| GN-6 | Handles and capabilities in `Data` | Not `Data`: `Io`, `Clock`, `Net`, `Fs`, `Rand`, `Env`, `Proc`, `Console`, `Log`, `Group`, std `Sender`, `Receiver`, `Locked`, `Reply` |

Rows updated in place: MB-2 (type parameters closed), MB-5 (bounds checked), T-15 and T-23
(package types and parameters judged).

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0031-bounds` | Accepts | `largest<T: Ord>` with `a > b` on direct operands; `f"{x}"` under `T: Show`; `Grow.grow(x)` under `T: Grow + Rise`; a law with `==` on `Self`; `Tag<fn() -> ()>` as `Data`; `x.show()` under `T: Show`; `T: Ord + Show`; `x.bump()` with `T: Bump` on a `mut` parameter; `Self` in a law; a blanket impl's method on `T`; `==` under `T: Data`, on records, sums, `()`, collections of them; `Pair<Int>` under `T: Show`; a conditional impl used where it holds; `+` on a type with `impl Add`; `T` passed where `U: Ord` and `T: Ord` |
| `check/1088-member-not-in-bound` | Rejects | E0199 for `x.show()` with no bound, a field on `T`, a law name, a type as a bound, `x.conv()` used as `Int` (GN-1: E0200); E0220 for two bounds declaring `m`; silent (members, operators, `f"{x}"`) when a bound did not resolve; E0240 for `f"{x}"` with no `Show` |
| `check/1077-interface-path-infer` | Rejects | Gains 027's two flipped functions: `Rank.cmp(x, y)` under `T: Rank` (E0199, fix), `Conv.conv(x)` with no bound (E0240) |
| `check/1089-mut-self-through-bound` | Rejects | E0400 on `x.bump()` with `x: T`, `T: Bump`, `x` a read parameter and a `let` |
| `check/1090-operator-needs-interface` | Rejects | E0200 for `<` on a package type without `Ord`, `+` without `Add`, `<` on `T` with no bound; E0250 for `==` on a record holding a function, on `Seq<Int>`, on `T` without `Data` |
| `check/1076-bound-not-met` | Rejects | Gains: E0240 at a generic call with an inferred argument, at a constructor, in a written `Pair<Crate>` (signature and `let`), at a conditional impl's method (MB-5), through a parameter (`p.show()` on `Pair<T>`), an enclosing parameter passed without its bound, inside a `test`; a type's bound in an `impl` header and in a field (`Ordered<T>`); E0250 for `T: Data` given a record holding a function (GN-3) |
| `check/1091-type-argument-count` | Rejects | E0200 for `Box<Int, Int>`, a bare `Box` for `Box<T>`, `List<Int, Int>`, `T<Int>`, `Int<Bool>`, `impl Conv for Coin` with `Conv<T>`, `impl Show<Int> for Coin`; nothing else at their uses |
| `check/0022-members` | Accepts | Unchanged: its generic code already conforms |

## Build

Two units, each committed and code-reviewed on its own: (1) members of `T`, interface paths on
`T`, operators, E0250, interpolation, the built-in table; (2) E0240 at uses, `written.rs` and
arity, conditional impls.

## Review

- spec-reviewer (design, d44d7ea): fix-then-ship, 9 MAJOR. Fixed in the note: GN-1 rigid
  interface parameters; interface paths on `T` (MB-8, 027 flips); direct operands in cases;
  interpolation's `Show` (GN-8); laws' `==` on `Self` (GN-10, reported); suppression on an
  unresolved bound widened; higher-kinded uses in GN-7; call-site type arguments recorded (GN-11,
  deferred); built-in table per section 6 (GN-9). MINORs: GN-3 marked a defect candidate; GN-13;
  `Map`/`Set` keys to STD-1's open item; `Ordered<T>` and #14's inputs added to 176.
- spec-reviewer (review, 0776bf6): fix-then-ship, 1 BLOCKER and 6 MAJOR, fixed. The BLOCKER was
  `bounds_known` counting deduplicated bounds, and std types or type parameters as bounds getting
  no E0199. `T.f` and `T.m` paths and IP-6 on `T` are typed; `Ordering`/`TrapKind` have no `Show`,
  and tuples' `Show` is `Unknown`. An operator chain gets one E0200, a repeated bound is GN-14,
  and the missing operator, interpolation and bound cases are added. MINORs: conditional-impl
  wording fixed; records land in the record step.
- rust-reviewer (review, 0776bf6): fix-then-ship. The BLOCKER (exponential `implements` on cyclic
  blanket impls) is fixed with a per-query in-progress stack and memo, pinned by
  `check/0033`, now `check/1650`.
  MAJORs fixed: tuples' `Show`; E0250's hint names the `T` inside. MINORs fixed: 177's comment,
  prelude-type bound case, `Self`-last convention documented. Deferred: memoising `bounds()`
  across queries.
- rust-reviewer (round 2, 15b073e): ship. MINORs fixed: split doc comments; `Group` takes no
  argument (DOC-SPEC 13). Deferred: `Self<Int>` and a qualified std bound unpinned.
- spec-reviewer (round 2, 15b073e): fix-then-ship, 4 MAJOR, fixed in the 009c commit: lost bounds
  inside a type (`Pair<T>` with `T: Nope`) now silence every check (`Env::lost_param`); an
  interface given arguments is E0199, not E0200; `T: json.Nope` reports once; cases for a met
  written bound, a written `Data` argument, both sites in one statement (GN-16). MINORs: `T.Level`
  is E0199; std arity is GN-17; E0350 and E0351 now emitted (019).

## As built

- Written types are checked in `kinds.rs`, which already walks every `PathType` with the type
  parameters in scope; no `written.rs`. `Env::arity` decides GN-7, and lowering gives `Unknown`
  for a wrong count, so uses are silent.
- A conditional impl's bound is judged as an inferred type argument: an impl method's signature
  carries the impl's parameters, which `sig_value` instantiates and records like a function's.
  `Found::Unmet` is not needed. The message names "the `impl` behind `show`".
- An annotation and a constructor that both name a failing argument are two sites, each
  reported; `check/1076` keeps them in separate functions.

## Rulings (rev 252)

The user ruled GN-1, GN-3 and GN-10 (decisions.md). Built here: GN-10. Laws are typed with
`Self` as the interface's own parameter; `==` or `!=` on `Self` in a law marks the interface, and
once every file is typed, each `impl` of it for a non-`Data` type is E0250 at the target
(`check/1096-law-needs-data`). GN-1 (`T: Into<String>`) is a grammar change touching the parser,
the formatter and every bound lookup: deferred to its own slice (open item GN-1).
- GN-18 ruled at rev 254: only written `law` blocks ask for `Data`. The prelude `Add`/`Mul` seeding
  from the round-4 fix pass is removed; `check/1096` now pins `impl Add`, `Sub`, `Mul` for a
  non-`Data` type as accepted.
