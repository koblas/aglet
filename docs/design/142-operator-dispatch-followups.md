# 142: operator impls on refinements, typed `old`, dispatch follow-ups

**Implements:** DOC-SPEC 12 (Refinements: "an operand of an operator is always read at the base
type", rev 493), 12 (`ensures`, `old(expr)`), 6 (Coherence, operator dispatch).
**Picks up:** #335 (W-2, ruling #330), #148 (TL-12), #142 (DI-F). **Status:** built (spec rev 501)

## Scope

1. **#335.** `impl Add`, `Sub`, `Mul` or `Ord` for a refinement is E0231, whatever its base
   implements. Today only an impl whose base already implements the interface is caught (DS-R);
   `type Tag = String len 1..=10` with `impl Add for Tag` is accepted, and `a + b` then reports
   E0200.
2. **#148.** The checker types `old(e)` in an `ensures` clause as `e`'s type, so an operator on it
   dispatches to a package `Add`, `Sub`, `Mul` or `Ord`. Lowering drops its `Ty::Unknown`
   fallback in `binary`.
3. **#142**, the four follow-ups of design 034:
   1. one list of the std members that order, in `std_sigs`;
   2. the `impl I for fn(…)` lookup in one place on `Env`;
   3. `mono::resolve` memoized;
   4. both lowering instance caps pinned by a case.

Not here: the refinement prover (`infer/interval.rs`) and generic inference (`inst_cycle.rs`),
owned by other slices. `agl api`'s operator site (API-10) needs no change: it reaches impls
through the live entries (`Env::live`, `impl_for`), which skip an `over_base` impl; nothing in
`api/` or `infer/reach.rs` loops over raw `env.impls`.

## Design

**#335 (`types/env.rs`, `types/impls.rs`).** `refined_base_of` gains a first branch: when the
interface is `Add`, `Sub`, `Mul` or `Ord` (prelude) and the target is a refinement, return
`Some(root)`, whatever the root implements. The impl is then an `over_base` entry, so every
existing filter (`key_impls`, `live`, `clash.rs`, `inst_cycle.rs`, `law_data`) drops it with no
edit there, and its members are not judged (one root cause, as DS-R).
`Check::over_base` keeps today's message when the base implements the interface (so
`check/1172-refinement-base-impl` is unchanged) and gives a new one when it does not:

> `Tag` is a refinement of `String`, and an operand of an operator is always read at its base
> type, so an `impl` of `Add` on a refinement would never run; for an operator of its own,
> declare a newtype in its place, as in `type Tag = new String`

**Cascade (OP-R2).** A rejected operator impl poisons its interface at its refinement: every
use of that interface at that type has the impl's E0231 as its root cause and reports nothing
more. `Env::poisoned(t, iface)` is true when `t` (or a refinement between `t` and its root) is
the target of an `over_base` impl of `Add`, `Sub`, `Mul` or `Ord` whose base lacks the
interface. Then:
- an operator whose operand has that type reports no E0200; `<` `<=` `>` `>=` type as `Bool`,
  `+` `-` `*` as `Unknown` (quiet downstream);
- a method of the interface (`a.cmp(b)`, `x.add(y)`) reports no member error and types as
  `Unknown`;
- a bound on that interface at that type (`Map<Batch, Int>`, `xs.sort()` on `List<Batch>`)
  counts as met (no E0240).
Uses of the type with no rejected impl keep their errors.

**#148 (`types/infer.rs`).** In `CallExpr` typing, when `ensures > 0`, the callee is a
`NameExpr` with text `old`, and it is neither a local (`res.locals`) nor a package item, the
call is the `old` form. The same conditions as `ensures_word` in `lower/body.rs`, so a
parameter or item named `old` stays that name in a clause too (OL-2, as `result` already
does). The form:
- with exactly one argument types as that argument; `old(old(n))` is `old(n)` (OL-3);
- with zero or two or more arguments is E0200 at the call ("`old` takes one expression") and
  types `Unknown`; no argument is indexed blindly (OL-1);
- whose argument mentions `result` is E0200 at that `result` ("`result` has no value on
  entry") (OL-1). Ruling #351 asks to confirm the codes.
Kept to one helper in `types/infer/`; `infer.rs` gets the call. Then `binary` in
`lower/body.rs` filters only `Ty::Prim` and `Ty::Unit` (via `root`); an operand that is still
`Unknown` there reaches `mono::resolve`, whose not-concrete error is an internal error. If the
suite shows another `Unknown` operand on a program that checks, the builder reports it rather
than restoring the fallback.

**#142.1 (`types/std_sigs.rs`, `lower/body.rs`, `agl-interp/src/eval.rs`).** A table in
`std_sigs`, `ORDERS: &[(&str owner, &str member, &str param)]`, with an accessor
`StdSigs::orders_by(owner, name) -> Option<&str>`, replaces the `match` in `std_ord`. The std
headers cannot be the marker: `Map.get/has/insert/remove` and the `Set` members sit under
unbounded headers. A unit test checks each row names an existing member with that type
parameter. The interpreter's side stops falling back: `Interp::order` with no order chosen
(`self.ord == None`) is an internal error ("an order the lowering did not choose"), so a native
that orders and is missing from `ORDERS` fails the suite instead of silently using the built-in
order. The codec path (`lower/codec.rs` `order`, `natives/json.rs`) already supplies an
`OrdBy`; the builder confirms every `i.order` caller runs with one set.

**#142.2 (`types/env.rs`, `types/infer/member.rs`, `lower/mono.rs`).** `Env::fn_impls(t)`:
the live entries with `key == ImplKey::Other` whose target is the function type `t`, from an
index built in `key_impls` (by target). `fn_impl_method` and `mono::resolve` both call it.

**#142.3 (`lower/mono.rs`).** `Mono` gains `resolved: HashMap<(Def, String, Ty), Target>`.
`resolve` looks the key up, computes on a miss, and stores. The `RefCell` borrow is released
before computing (computing calls `instance`, which borrows `mono`); `Target` is `Clone`. A
`Fail` is cached too (it is deterministic per key).

**#142.4.** Both caps are reachable by a program that checks, since DI-3 rejects only cycles: a
chain of generic functions, each calling the next at two wrappers (`List<T>` and `Option<T>`),
doubles its distinct type arguments per level without a cycle. One case per cap, each a
`test/` case whose test reaches the not-built node:
- per declaration (500): one chain of 10 levels, so the last declaration needs 512 instances
  while the package holds about 1,500;
- per package (2,000): four disjoint chains of 9 levels, each declaration at most 256
  instances, together 2,044.

The per-declaration figure: 511 instances before the last level, which then stops at 500.
Both cases check and have a finite set of copies, so DOC-SPEC 6 says they run: the not-built
result is an implementation limit that departs from the spec, kept as DI-3's backstop and
tracked by #352, not a resolved gap.

## Errors and recovery

- E0231 (new reason) at the interface path of the impl, as DS-R. The impl takes no part in
  lookup; its members are not judged; operators on the refinement report nothing more.
- Typing `old(e)` can surface a diagnostic that `Unknown` hid (an operand mismatch, a member
  error on `old(x).m()`). That is the intended change: one diagnostic at the real cause.
- No new internal error on a program that checks; lowering's not-built node past a cap is the
  existing DI-3 backstop.

## Spec gaps

- **OP-R1** (W-2 message): the new reason is given only when the base lacks the interface; a
  base that has it keeps DS-R's "second implementation" reason. Both are E0231 at the same span.
- **OP-R2** (cascade): a rejected operator impl poisons its interface at the refinement:
  operators, the interface's methods and its bounds there add nothing. One root cause.
- **TL-12** (resolved): `old(e)` has `e`'s type; TL-8's sentence on built-in operators is
  superseded.
- **OL-1**: `old` with other than one argument, or with `result` inside, is E0200 (spec gives
  no code; ruling #351).
- **OL-2**: a local or item named `old` is that name inside `ensures` (as lowering does today,
  and as `result` is typed); ruling #351 asks whether DOC-SPEC 1 makes `old` reserved there.
- **OL-3**: `old(old(e))` is `old(e)`.
- **DI-3 amended**: both caps are reachable without a cycle; the not-built result departs from
  DOC-SPEC 6 and is deferred to #352.
- **DI-F1**: the members that order are listed once in `std_sigs`; the interpreter treats a
  missing order as an internal error, and `test/0038-ordering-members` calls every row at a
  package `Ord` that differs from the built-in order.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0044-refinement-operators-at-base` | accepts | refinements of `String`, `List` and `Int` used with `<`, `+`, `-`, `*` at the base; a refinement's own `impl Show`/package interface stands (#302) |
| `check/1130-operator-impl-on-refinement` | rejects | E0231 for `Add`, `Sub`, `Mul` on `String len`, `Ord` on `List<Int> len`, `Mul` on a refinement of a refinement; `+ - * < >=`, `.add`, `.cmp`, a `Map` key and `sort` that add nothing (OP-R1, OP-R2) |
| `check/1131-old-operand-typed` | rejects | `old(n) + 1.5` is an operator error, `old(n).nope()` a member error (TL-12) |
| `check/0045-old-forms` | accepts | `old(old(n))`; a parameter named `old` (OL-2, OL-3) |
| `check/1132-old-forms` | rejects | `old()`, `old(n, n)`, `old(result)` (OL-1) |
| `test/0038-ordering-members` | accepts | every `ORDERS` row at a reversed package `Ord` (DI-F1) |
| `test/0037-old-operand-dispatch` | accepts | `ensures m == old(m) + Money(1)` and `ensures m < old(m)` hold only through the package `Add` and `Ord` |
| `test/1011-old-operand-contract` | rejects | the same clause false through the impl: a `Contract` trap |
| `test/1012-instances-per-declaration` | rejects | the 500-per-declaration cap's not-built message |
| `test/1013-instances-per-package` | rejects | the 2,000-per-package cap's not-built message |

## Review

- spec-reviewer (design, 35febeba): fix-then-ship — 5 MAJOR fixed in this revision (package-cap
  count, cascade typing, methods and bounds in OP-R2, `old` shadowing recorded as OL-2, `old`
  arity and `result` as OL-1); MINORs: nested refinement case added, DI-3 limit deferred (#352), DI-F1
  coverage case added
- spec-reviewer (review, 9ea6e574): fix-then-ship — 4 MAJOR fixed in 7579e8d5 (nested `old` at run
  time, OL-2 shadowing in scope, OL-4 ruled #363, generic cascade deferred #364); MINORs fixed
  (boundary uses, TL-8/TL-12 rows, generic-refinement hint)
- rust-reviewer (review, 9ea6e574): fix-then-ship — 4 MAJOR fixed in 7579e8d5 (nested `old`,
  bound cascade narrowed and deferred #364, one diagnostic per `result`, chain-walk and
  unresolved-base cases); MINORs: ORDERS reverse check deferred #365, old-form decided once
  (checker facts read by lowering) fixed
