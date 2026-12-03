# 020: Slice GN-1, bounds with type arguments

**Implements:** DOC-SPEC (rev 254) 2 (`TypeParam = Upper [ ":" Bound { "+" Bound } ]`,
`Bound = TypePath [ TypeArgs ]`), 6 (Bounds; Checked at the definition: E0240; Generic
interfaces: "A type implements a given interface at most once, whatever the arguments";
Conditional implementations), 13 (E0196, E0199, E0200, E0240, E0250). **Pitfalls:** IMP-23.
**Supersedes:** GN-1's interim reading in design 018 (an interface's parameters rigid under a
bound). **Status:** built

## Scope

| In | Out |
| --- | --- |
| Parse and format `T: Into<String>`, `T: m.Conv<Int> + Show`, on every owner of `TypeParams` (type, interface, `impl`, function, method) | Type arguments written at a call (GN-11) |
| A bound's arguments resolved and kind-checked like any written type (E0199, E0200 inside them) | Std generics' arity (GN-17), std bounds (STD-1) |
| The bound's interface given the wrong number of arguments: E0200 at the bound (as the `impl` header, GN-7) | Laws (GEN-1); E0440 and resource types as a bound's argument (`T: Into<Io>`), not built for any type argument yet (open item GN-27) |
| A bound's arguments meeting the bounds of the interface's own parameters: E0240 | |
| `x.m()` / `T.f()` through `T: I<A>`: the interface's parameters read as `A` (`x.into()` is a `String`) | |
| E0240 when a type argument implements the interface with other arguments: at an inferred argument, a written type, a conditional impl's bound, a union member | |
| Deprecated replacements (`deprecate.rs`) and `pub` exposure (`exposed.rs`) see the arguments | |

## Design

- **Syntax.** New `SyntaxKind::Bound` node, a child of `TypeParam`: `[ lower "." ] Upper [ TypeArgs ]`.
  A node of its own, not a `PathType`, so walkers that treat every `PathType` as a type
  (`kinds.rs` `an_interface`, `scope.rs`) do not take a bound for one. `TypeArgs` is the shared
  type-argument parser, so `>>` closes two lists as it does in types. The formatter prints a
  `Bound` like a `PathType`: no space around `.` or before `<`.
- **`Ast::bounds(n) -> Vec<BoundNode { node, qual, name }>`** reads the `Bound` children. All six
  callers move together (`scope.rs`, `deprecate.rs`, `exposed.rs`, `env.rs` ×2, `kinds.rs`).
- **`ty::Bound { iface: Def, args: Vec<Ty> }`**, displayed as `Into<String>` through `show_ty`.
  `Env::bounds(p) -> Vec<Bound>`: each `Bound` node's head through `bound_def`, its arguments
  lowered in the owner's scope: the owner's parameters, the enclosing `impl`'s or interface's
  (found as the top-level item whose preorder range holds the owner), and `Self`. An interface's
  `Self` is bounded by the interface with its own parameters as arguments. A bound whose head is
  not an interface, or whose argument count is wrong, drops out and `bounds_known` is false, so
  the body stays silent behind its one diagnostic.
- **`implements(t, &Bound) -> Tri`.** The query cache keys on `(Ty, Bound)`.
  - `Param`: a bound of `p` with the same interface and `args_match` its arguments; else blanket
    impls.
  - Impls (`by_impl`, `unmet`): `fit` runs over the target **and** the impl's interface
    arguments with one shared `binds`, so `impl<U> Conv<U> for Box<U>` gives `Box<Int>` only
    `Conv<Int>`. The impl's own parameter bounds are substituted with `binds` before judging.
  - Built-in and `Data` rows are unchanged (prelude interfaces take no arguments).
  - Unions: each member against the same `Bound`.
  - `args_match(a, b) -> Tri`: `Yes` when equal; `Unknown` when either side holds `Unknown`, a
    variable or a lost parameter; `No` otherwise. No subtyping (GN-21).
- **Substitution at uses.** A bound's arguments may name the owner's other parameters
  (`fn f<T: Into<U>, U>`). Each use substitutes the instantiation before judging:
  `check_bound_uses` keeps the call's whole var map per entry; `kinds.rs` `written` maps the
  declaration's parameters to the written arguments; `unmet` uses the impl's `binds`.
- **Members.** `Found::Bound(Bound)`; `bound_sig` maps `Self` to the receiver and each of the
  interface's own parameters to the bound's argument. `I.m(x)` on a parameter (`Conv.conv(x)`)
  finds the bound by interface and reads its arguments the same way.
- **Written bound checks** (`kinds.rs`, at each `Bound`): E0199 for a non-interface head (as
  today); E0200 for the argument count (`written`'s arity, generalised from `PathType` to
  `Bound`); E0240 for an argument failing the interface parameter's bound (`written`'s bound
  loop). E0196 for an interface named twice (GN-14, widened by GN-23).
- **Messages.** E0240 names the bound with its arguments: "`Coin` does not implement
  `Into<String>`, which `f`'s parameter `T` needs: it implements `Into<Int>`" when an impl or
  bound of the interface exists with other arguments; else as today.

## Errors and recovery

- A bound with the wrong argument count: E0200 at the bound; the parameter is lost (no member,
  operator, interpolation or E0240 diagnostic on it).
- An argument that does not resolve (`Into<Nope>`): E0199 inside it; the argument lowers to
  `Unknown`, so `args_match` is `Unknown` and every use is silent.
- An interface as an argument (`Into<Show>`): E0199 from `an_interface`; lowers to `Unknown`.
- E0240 changes no type; nothing cascades.
- Parse errors inside `TypeArgs` recover as in types (`Into<>`: one "expected a type").

## Spec gaps

| ID | Question | Reading |
| --- | --- | --- |
| GN-21 | Do bound arguments match through subtyping (`Into<Name>` for `Into<String>`, `Name` a refinement)? | No: exact. Section 6's subtyping list does not reach type arguments of an interface |
| GN-22 | Wrong argument count on a bound's interface (`T: Conv` for `Conv<U>`, `T: Show<Int>`) | E0200 at the bound, as the `impl` header (GN-7); the parameter is lost |
| GN-23 | One interface named twice with any arguments (`T: Conv<Int> + Conv<String>`, `T: Conv<U> + Conv<V>`): never meaningful ("at most once, whatever the arguments") | E0196 at the second whatever its arguments, "`Conv` is already a bound of `T`: a type implements an interface once, so name it once" (GN-14 widened into one rule). The first stays |
| GN-24 | `fn f<T: Into<U>, U>(x: T) -> U` called as `let s = f(coin)` with `impl Into<Int> for Coin`: does the impl fix `U`? | No. Type arguments come from the call's arguments and the expected type (DOC-SPEC 6); there are no associated types. `U` is undecided: E0210. `let s: Int = f(coin)` is accepted, `let s: String = f(coin)` is E0240 ("it implements `Into<Int>`") |
| GN-25 | A parameter bounded by `Conv<A>` when a blanket impl gives `Conv<B>` | The bound decides: `T` implements `Conv` only as `Conv<A>`; `t.conv()` is the bound's. Blanket impls are consulted only for interfaces no bound names |
| GN-26 | A private type inside a `pub` item's bound arguments (`pub fn f<T: Into<Secret>>`) | E0197: a bound's arguments are part of the public signature, as its head is (N-30), opaque types included |
| GN-1 | (ruled rev 252) | Built: interface parameters read as the bound's arguments; the rigid reading is withdrawn |

GN-18 to GN-20 are taken in `decisions.md`.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `parse/0044-bound-arguments` | Accepts | `<T: Into<String>>` (`>>`), `T: m.Conv<List<Int>> + Show`, bounds on type, interface, impl and fn |
| `parse/1078-bound-arguments-malformed` | Rejects | `Into<>`, unclosed `Into<String`, `T: <Int>`: one diagnostic each |
| `fmt/1049-bound-arguments` | Formats | `T:Into < String >+Show` normalised; a comment inside the arguments; idempotent |
| `check/0034-bound-arguments` | Accepts | matching impl at a call, constructor and written type; conditional and blanket impls; a bound passed through `T: Into<String>`; `x.into()` used as `String`; `T.make()` via `Make<U>`; `Conv.conv(x)` typed by the bound; `T: Into<U>`; a union whose members all meet it; impl params in a method's bound |
| `check/1097-bound-arguments-unmet` | Rejects | E0240 for `impl Into<Int>` where `Into<String>` is needed (call, constructor, written type, conditional impl, union member, through a parameter's other bound); exact match (GN-21); `x.into()` as `Int` under `Into<String>` is E0200 |
| `check/1098-bound-arguments-written` | Rejects | E0200 arity (`T: Conv`, `T: Show<Int>`) with a silent body; E0199 `Into<Nope>` once; E0199 `Into<Show>`; E0196 for a second `Conv` with different or parameter arguments (GN-23); `Conv<Nope> + Conv<Int>`: E0199 and E0196, nothing else; E0240 for an argument failing the interface parameter's bound |
| `check/1099-bound-argument-bounds` | Rejects | Under `interface Conv<U: Show>`: E0240 for `T: Conv<Bytes>` and for `T: Conv<V>` with unbounded `V`; under `Conv<U: Data>`: E0250 for `T: Conv<fn() -> Int>`; E0200 for a union argument `Into<A \| B>` with silent uses; E0210 for `let s = f(coin)` (GN-24) |
| `check/0034` additions | Accepts | `V: Show` passed to `Conv<V>`; `Conv<Coin>` with `impl Show for Coin`; `T: Conv<T>`; `Into<Result<Int, A \| B>>`; `let s: String = f(coin)`; GN-25's bound winning over a blanket impl |
| `check/1084-duplicate-impl` | Rejects | Regression pin: coherence (E0231) still matches targets only |
| `check/1088-member-not-in-bound` | Rejects | `conv_int<T: Conv>` flips: E0200 at the bound, body silent |
| `check/1xxx` deprecate, exposed | Rejects | A replacement whose bound arguments differ (existing deprecate case); a private type in a `pub` fn's bound argument (1085) |

## Review

- spec-reviewer (design, 4bedd07): fix-then-ship, 4 MAJOR fixed in the note: GN-24 (no
  inference through an impl; E0210), GN-23 widened to any arguments, E0250 and
  parameter-argument cases (`check/1099`), `T: Conv<T>`. MINORs taken: GN-25, GN-26, union
  argument case, 184 pin, E0440 for bound arguments deferred (open item).
- spec-reviewer (review, 1a8d319): fix-then-ship, 4 MAJOR fixed: `I.m(x)` forced by E0220 is
  typed by the bound (E0200 on a mismatch); `T.f()` through a blanket impl reads the impl's
  arguments; a union method is typed when its members share the arguments (different ones:
  GN-28, left for a user ruling); missing pins added (cross-module, `Data` accepting, GN-25
  rejecting, GN-26 accepting, an impl parameter in a method's bound). MINORs fixed: structural
  `args_match` (`Option<_>` is never `String`), union E0240 names the member, E0196 names
  `conv.Conv` as written. `T: Self` recorded as GN-29 (spec defect candidate).
- rust-reviewer (review, 1a8d319): fix-then-ship, 2 MAJOR fixed: `written_bounds` memoised per
  parameter on `Env` (16,000-function file: 0.9s release); untested branches pinned (impl
  parameter in a method's bound, `Self`'s bound with arguments in a law, a qualified bound with
  arguments, a blanket impl through `T.f`). MINORs fixed: one `Ast::type_args` for both arity
  sites, `any_args` documented as never `Yes`. Accepted: a wrong-arity bound hides errors nested
  in its arguments (one root cause).

## As built

- `Bound` is its own CST node; `Ast::bounds` returns `BoundRef`s, and every caller reads the
  node's `TypeArgs`.
- `Env::bounds` is memoised in `Env::bound_memo`; `param_scope` finds the enclosing `impl` or
  interface as the top-level item whose preorder range holds the owner.
- `implemented_as` names the arguments a type implements an interface with, for E0240's
  message, for `T.f()` through a blanket impl, and for union methods.
