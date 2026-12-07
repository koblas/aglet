# 380: unbound and maybe-resource values

**Implements:** DOC-SPEC 10 rules 1, 4, 6 and 7. **Pitfalls:** IMP-12. **Status:** built

## Scope

The four leftovers of design 294: #380 (SL-38b), #386 (SL-38c), #390 (RS-25b), #391 (STB-D1b).
No new codes; E0421, E0422, E0500, E0501 and E0503 only. Patterns on a new value stay design
294's. A `?` that leaves a scope still abandons what is held (IMP-12); nothing here changes that.

## Design

**#380, a maybe-resource value (linear.rs).** One helper, `maybe_holds(t) -> Option<bool>`:
when `holds_resource(t)` is `Unknown`, substitute each of the function's type parameters that
may take a resource (rule 6; `capture.rs` `only_in_resources` / `as_resource`) by a resource
and ask again; `Some(must)` when it then holds one. Every place the pass asks "does this type
hold a resource" for a binding asks the helper too: `declare` (owning a slot), `lend_param`
(a lent parameter, E0503) and the closure-capture check (E0421). So these are all reported as
for a real resource, the caller may pass one (rule 1, never copied):

- `let s = w.s; let (t, _) = (s, s)`: E0501 at the second `s`;
- a tuple holder copied: `let o = (w.s, 1); let (a, _) = o; let (b, _) = o`: E0501;
- a field of a lent value given away: `fn l<S>(w: Wrap<S>) -> Wrap<S> { return Wrap(w.s) }`:
  E0503;
- a capture used as owned twice: `let f = fn() -> Wrap<S> { Wrap(s) }`: E0421.

`must`: true when **any** resource head the parameter sits in, in the signature, declares
`requires` (rule 6: "one that declares `requires` tracks a value of that parameter as one to
finish"). A drop is then E0500. Otherwise the value releases itself. `S: Data` is never a
resource, so a bounded `S: Data` copied twice stays accepted (SL-29). `env.wrapped_param` is
not changed, so nothing outside this pass moves.

**#386, a non-resource `impl` parameter (capture.rs `type_arg_second_class`).** The `ImplDecl`
branch returns `head_arg`'s answer only when the impl's type is a resource head. For any other
impl, the argument goes to `type_arg_resource` as a function's type parameter does, with the
SL-29 exemption (every use in the method's signature inside a resource head's arguments). This
is decision SL-29 applied to a method; no new reading. The span is the function analogue's
(`keep(take r)` reports at the callee), so `Plain.wrap(take r)` reports at `Plain.wrap`.

**#390, an unbound `requires` value (linear.rs `call`, `expr_item`).** A value that is not a
place (not a name or field path: a call, a `?`, a method call, a tuple literal, through
parentheses) whose type `holds_required == Yes` (a `Result`, `Option` or tuple holding one
counts, rule 4) and that is not given away (a `take` argument, a `take` receiver, `return`, a
tail, a `let` initializer, a constructor argument, a `match` scrutinee, which design 294
covers) is dropped at the end of its statement: E0500 at that value's span. Positions:

- a read receiver (`files.create("a")?.write_string("x")?`; `make(files)?.w.finish()`, where
  `.w` reads a field of the temporary `make(files)?`);
- a read argument (`peek(make(files)?)`, `peek_r(make(files))`, `peek_t((make(files)?, 1))`);
- the base of a field read (`let w = make(files)?.w`).

One report per temporary: the outermost dropped holder only, so `make(files)?.w.finish()` is
one E0500 at `make(files)?`. The span is the temporary's, not RS-25's first field give-away:
the value has no name, and its own span is what the reader must change. An expression
statement whose own value is E0330 (unused-value), `make(files)?` or `make(files)?.w`, gets no
E0500 for the temporaries in its field-base chain: one root cause. `let _ = make(files)?` is
E0331's alone. A take-self call on a temporary (`make(files)?.close()`) is silent.

**#391, a copied lambda parameter (wrapped.rs `reported_lit_params`).** After collecting the
lambda parameter bindings, add to a fixed point each binding inside that lambda whose value
comes from one already in the set: a `let` initializer, a `match` scrutinee or an `is`/`if`
subject that is, through parentheses, a name in the set, or a tuple literal holding one in the
position the pattern binds. `let q = p`, `match p { q => … }` and `let (q, _) = (p, 1)` then
give no second E0422 at `q.is_some()`. The E0503 at `let q = p` stays: a lent value given away
is a separate rule (decision STB-3b).

## Errors and recovery

Every new report comes from the linearity pass, which runs only on a typed body; a temporary
of `Unknown` type is never `requires`. A temporary on a path `?` leaves early is reported for
the normal path only (IMP-12). #380's slots follow the existing slot rules, so E0501 then a
give-away is one report.

## Spec gaps

- **RS-25b.** Rule 4 says "a value of such a type", named or not. An unbound `requires` value
  is dropped at its statement's end: E0500 at the value, once.
- **SL-38b.** A maybe-resource value is tracked as a resource; `must` when any head it sits in
  declares `requires` (the literal text says "one that declares").
- **STB-3b.** In a lambda whose parameter's type argument is E0422's, that E0422 also covers
  the parameter's copies; the E0503 for giving away the lent parameter stays.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| check/1206-maybe-resource-used-twice | rejects | #380: E0501 twice-used and tuple copy; E0503 lent field; E0421 capture; E0500 under a `requires` head (any-head) |
| check/1207-resource-to-plain-impl | rejects | #386: E0422 for a resource and for a maybe-resource param |
| check/1208-unbound-required-value | rejects | #390: one E0500 per temporary (receiver, field base, argument, `Result` and tuple holders); E0330 alone for bare statements; E0331 alone for `let _` |
| check/1209-copied-lambda-param | rejects | #391: one E0422 at `gen` for `let`, `match` and tuple copies; E0503 for each give-away |
| check/0048-maybe-resource-used-once | accepts | #380: used once, moved, returned; dropped under a head with no `requires`; `S: Data` copied |
| check/0049-plain-impl-plain-arg | accepts | #386: plain arg to a plain impl; resource-only uses in its sig |
| check/0054-unbound-required-given | accepts | #390: take-self finish, `return`, tail, `take` arg |

## Review

- spec-reviewer (design): fix-then-ship — 4 MAJOR and 3 MINOR fixed in this revision.
- spec-reviewer (review, b91b4c3d): fix-then-ship — 4 MAJOR fixed in 58c8462f (string interpolation deferred, #408), 3 MINOR fixed or impossible (`agl fmt` strips the parens a parenthesised pin needs)
- rust-reviewer (review, b91b4c3d): fix-then-ship — 3 MAJOR and 3 MINOR fixed in 58c8462f
- spec-reviewer (review round 2, 018dc270): ship
- rust-reviewer (review round 2, 018dc270): ship — 1 MINOR deferred (#411)

Built departures: #386 with a receiver is decided by the receiver's written type
(check/1217-plain-impl-param-through-receiver); #390 keeps E0500 beside an E0422 at the same
call (STB-3), so check/1151-resource-stored gains three; check/1216-unbound-required-holder-receiver
pins it. Deferred: #408 (values inside `${…}` are not tracked), #411 (copy chains past 256 hops).
