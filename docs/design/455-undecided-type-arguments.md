# 455: E0210 at every undecided type argument

**Implements:** DOC-SPEC 6 ("Type arguments"), DOC-SPEC 5 ("Closures", E0210). **Status:** built

## Scope

DOC-SPEC 6: type arguments "are inferred from the arguments and the expected type, and written
out as `json.decode<Order>(text)` when neither decides (E0210)". Today E0210 reaches only an
unannotated `let`/`var` (T-9), a bare call statement (SH-11b) and `t.forall` (T-9c). Every other
call whose type argument nothing decides checks clean, and then:

- a user generic call fails at run time: "internal error: a generic call whose type arguments
  are not known" (`g(fn(x) { 1 })` with `fn g<T: Data>(f: fn(T) -> Int)`, `mk().len()`);
- `json.decode` / `json.encode` / `http.json` fail with "not built … the checker has not
  settled (#149)" (`json.decode(s).is_ok()`), from `lower/body.rs` `std_codec`;
- a built-in std generic runs, on a type nobody chose (`Seq.empty().count()`,
  `Seq.empty().min() == None` through `order_by`'s `OrdBy::Builtin` fallback).

This slice reports E0210 at each such call and removes the two lowering fallbacks. Out of scope:
member-site E0210 for an undecided receiver (`member.rs` ~2225), which stays as it is.


## Design

- **`infer/undecided.rs`** (new, `impl Walk`): `fn undecided_calls(&mut self)`, called from
  `finish` after `undecided_foralls()` (one line in `infer.rs`; nothing in the walk). Its place
  in `finish` is chosen so that `late_conversions` keeps its own E0210 (1265's expected file
  unchanged) and `report_untyped_lits` adds nothing for `g(fn(x) { 1 })`.
- Input is `facts.targs: HashMap<u32, Vec<(ParamId, Ty)>>`, which already holds every generic
  call site's instantiated type arguments, each the fresh variable that site created
  (`record_bound_uses`, `member.rs` ~1725, constructors). Sites are visited in **source order**
  of their node's span (start, then end); the map's order never reaches output.
- **Which site reports (the site that created the variable).** Pass 1, in source order: a site
  *owns* a type argument whose fresh variable resolves to a bare unbound variable. It reports
  those of its owned parameters that are not `quiet` (DI-5b/SL-12, checked per parameter),
  then binds their variables to `Unknown`. Pass 2, in source order: any site whose type
  arguments still hold a free variable (only inside a structure, as for `[]`'s element under
  `len`) reports likewise and binds. So `id(mk()).len()` reports at `mk`, not `id` (whose `T` is
  `List<V>`, decided by its argument); calls sharing a root report once.
- One diagnostic per site, naming every non-quiet undecided parameter, at the site's span (the
  node `forall_site` uses). Message:
  - when the site's parameters can be written (`callees[n]` has a writable type-argument list):
    "cannot infer type argument `T` of `g`: write it, as in `g<…>(…)`" (several: "type
    arguments `K`, `V`");
  - otherwise (a receiver-owned parameter such as `len`'s `T`, a constructor such as `None`,
    `Ok`): "cannot infer type argument `E` of `Ok`: give the value a written type, as in an
    annotated `let`".
  No fix: the type is not known.
- A type argument that resolves to a type parameter of the enclosing function is decided (no
  free variable), as in T-9c. Literal defaulting (T-4) has run by `finish`: `id(1)` is `Int`.
- `t.forall` sites are bound to `Unknown` by `undecided_foralls` first, so they keep T-9c's
  message and are skipped here.
- **Earlier E0210/E0330 sites bind their variables** so this pass stays quiet on them (one
  diagnostic per root cause): `ambiguous_member` (`infer.rs` ~950, DI-5), the undecided-receiver
  site (`member.rs` ~2225, its receiver/`Self` variable), and `discard` (`infer.rs` ~2456,
  every free variable of the value, not only a bare `Var`). Each binds its free variables to
  `Unknown` or adds them to `quiet_vars`. Expected files of `check/1077-*`, `check/1133-*`,
  `check/1134-*`, `check/1208-*`, `check/1265-*` and `check/1288-*` do not change.
- **Lowering.** `std_codec`'s `mono::undecided` arm and `order_by`'s `mono::undecided →
  OrdBy::Builtin` arm become internal errors like `forall_codec`'s ("checked input never reaches
  here"). `mono::undecided` is removed if it has no caller left.

- **As built (fix pass).** Sites are ordered by the end of their enclosing call, then start, so
  the innermost creating call reports first (`id(z()) == id(z())` reports at the first `z`). The
  hook runs after `late_conversions`. Quieting is per variable, never by span: `call_type`'s
  SL-12 push goes to a separate `call_quiet` list, which `quiet()` reads (T-9, SH-11b,
  `t.forall` unchanged) and this pass does not; the root-cause errors that leave variables open
  (E0200 at `mismatch`, E0240 at `check_bound_uses`, `ctor_not_value`, `no_member`, the
  undecided receiver, DI-5's member, `discard`, `guard_else`) bind or quiet their own variables.
  The skip for a parameter a call never mentions covers only an owner's parameter on a static
  call (`static_site`, `Seq.range`). The method-receiver retry in `sig_value` relaxes a
  refinement receiver to its base with the arguments substituted (`Env::root_applied`), and a
  prelude refinement's `.of` is typed through `sig_value` (`Natural.of(1)` is
  `Option<Natural>`, not `Unknown`).

## Errors and recovery

- E0210 (existing code) at the creating call. After it the type argument is `Unknown`, which is
  quiet: no E0200/E0199 cascades, no second E0210 at an enclosing call or closure parameter.
- No E0210 when the root cause is reported: an E0210 at a `let` (T-9), a bare statement's E0330
  or E0210 (SH-11b), DI-5's member E0210, an undecided receiver's E0210, a conversion's E0210,
  a call that does not match its signature, or an argument with an error (err_fed /
  quiet_vars). With two parameters, only the one no error fed is named.

## Spec gaps

- **T-9d (amends T-9, T-9c, T-16, SH-11b).** Every call (function, method, constructor) whose
  type argument is undecided once the file is inferred and literals defaulted is E0210, at the
  call that created the variable; one per call; calls sharing a variable report once. DOC-SPEC 6
  names E0210 but not its site; the creating call is the one with "nothing to go on" and takes
  the smallest fix.
- **T-9e.** `?` does not decide the error type of its operand: `let n = f()?` with
  `fn f<E>() -> Result<Int, E>` is E0210 at `f`. DOC-SPEC 7 "Propagation" only requires the
  enclosing error set to hold `E`; any `E` it holds would do, so nothing decides it.
- **Breaking.** These checked clean before and are now E0210: `Seq.empty().count()`,
  `Seq.empty().min() == None`, `[].len()`, `None == None`, `match Ok(1) { … }` (`E` undecided),
  `json.decode(s).is_ok()`, `f()?` above, and any generic call nothing decides. Title
  `feat(check)!`, footer: "a call whose type argument neither its arguments nor the expected
  type decide is now E0210; write the type argument or annotate the value".

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/1293-undecided-call-type-argument` | rejects | E0210 at `json.decode(s).is_ok()`, `g(fn(x) { 1 })` (one, at `g`), `mk().len()`, `Seq.empty().count()`, `Seq.empty().min() == None`, two undecided parameters (one diagnostic) |
| `check/1294-undecided-call-one-per-cause` | rejects | `id(mk()).len()` one E0210 at `mk`; `let y = mk()` the `let`'s alone; `two(nope)` E0199 plus E0210 naming `B` only; unrelated E0210s both reported |
| `check/1295-undecided-value-type-argument` | rejects | receiver-owned and constructor sites, annotate message: `[].len()`, `None == None`, `match Ok(1) { … }` |
| `check/1296-undecided-propagated-error` | rejects | T-9e: `let n = f()?` E0210 at `f` |
| `check/0094-decided-call-type-arguments` | accepts | decided by an argument, the expected type, a later argument (`same(mk(), with: [1])`), literal default `id(1)`, enclosing type parameter, written `mk<Int>()`, `json.decode<Int>(s)`, `g(fn(x: Int) { 1 })`, `f<Oops>()?` |
| `test/0068-written-type-arguments-run` | accepts | runs `Seq.empty<Int>().min() == None`, `json.decode<Int>("1").is_ok()`, `mk<Int>().len()`, `[1].map<Int>(…)` |

## Review

- spec-reviewer (design, e14e78d8): fix-then-ship — 6 MAJOR, 3 MINOR, all taken into this note (creating-site rule, binding at earlier E0210 sites, annotate message, T-9e, breaking list, run case)
- spec-reviewer (review, bb02e703): fix-then-ship — 3 MAJOR, 2 MINOR fixed in a36e8546
- rust-reviewer (review, bb02e703): fix-then-ship — 3 MAJOR, 3 MINOR fixed in a36e8546

Deferred: generic refinement as an argument (#490). Ruling: package owner parameter on a static call (#491).
- spec-reviewer (review round 2, a36e8546): ship — owner-parameter skip opened as ruling #491, cited in T-9d
- rust-reviewer (review round 2, a36e8546): ship — quiet roots now resolved once per pass (81fb25d1)
