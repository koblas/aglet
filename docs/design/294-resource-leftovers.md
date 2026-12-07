# 294: Resource and linearity leftovers

**Implements:** DOC-SPEC 10 (Resources, rules 4 and 6), DOC-SPEC 6 (Generics: "No error comes
from inside an instantiated body"), DOC-SPEC 8 (patterns, E0200). Spec cache rev 493.
**Pitfalls:** IMP-12. **Status:** built

Closes #294 (RS-12b), #300 (CV-059b), #312 (STB-D1) and #355 (SL-29b). Each was probed on
`main` at 358dda25; the observed behaviour is quoted under each item.

## Scope

1. **#294, a `requires` value finished field by field.** Decision RS-12: a value of a `requires`
   type is never finished field by field outside its own methods. Today `i.w.finish()` on
   `i: Inner` (`resource type Inner requires done = { w: stream.Writer<fs.File> }`) is silent, and
   so is a following `i.done()`; `self.inner.w.finish()` inside `Outer`'s named method is silent.
2. **#355, a resource-taking type parameter in a body.** For `fn h<S>(w: Wrap<S>)` with
   `resource type Wrap<S>`, `only_in_resources(S)` holds, so `S` may be a resource (rule 6). The
   body forms `let xs: List<S>`, `var v: Option<S>`, `let p: Plain<S>` (`Plain` not a resource),
   `fn(x: List<S>) -> Int` and the inferred `[s]` with `s: S` are all silent today.
3. **#312 item 1.** `gen(o, fn(p) { p.is_some() })` with `o: Option<fs.File>` reports E0422 at
   `gen` (type argument) and again at `p.is_some()` (`infer/wrapped.rs`). One root cause.
4. **#312 item 3.** `match v { json.Error(a, b) => … }` on `json.Value` says "the pattern `Error`
   matches `json.Error`": the pattern is printed unqualified.
5. **#312 item 2.** `exhaust.rs` `variant_name` falls back to `format!("{m}.{v}")` when the file
   does not import the std module. Reachable: module `app.b` imports `std.json` and exports
   `pub fn opt() -> Option<json.Value>`; `main.agl` imports only `app.b` and writes
   `match b.opt() { None => 0 }`. E0107 offers the safe fix `Some(json.Null) => todo, …`, which
   names `json`, a qualifier the file cannot write (E0199 once applied). Choice: the E0107 is
   kept with its message, and the fix is dropped when any arm it would write names a module
   the file has no qualifier for; the same holds for a package module (`Some(Red)` for a
   `c.Color` reached through `app.b`, found in design review). Adding the import was rejected: it can clash with a name the
   file already binds, and a fix stays one edit.
6. **#300.** (a) `bare_use`'s `resource_head => false` arm now decides an outcome: on `main` at
   358dda25, `fn a<T>(h: take Holder<T>) -> Int { let x = h.item; return give(take x) }` is
   accepted, and dropping the arm would make `T` "never a resource" and report E0502 at `take x`.
   An accepting case pins it with a callee
   that may take a resource (`impl<U> Holder<U> { fn make(x: take U) -> Holder<U> }`), and the
   builder confirms the case goes red with the arm removed. The issue's own callee
   (`fn give<U>(x: take U)`, whose `U` is used bare) may not take a resource, so passing `x: T`
   there becomes E0422 under SL-38 below. (b) `outside_grown`'s depth cap (`inst_cycle.rs`, literal 64)
   answers "no edge", which can miss an instantiation cycle (E0251). It becomes `MAX_DEPTH` and
   answers "edge" (`true`): a missed cycle makes instantiation diverge, a spurious edge costs at
   most an E0251 on a signature type nested over 128 deep. Pinned by a unit test, not a case
   (a 129-deep type is not a useful program). (c) The `Ty::Union` arms of `bare_use` and
   `outside_grown` stay as they are: they share the match arm with `Named` and `Tuple`, so
   removing them adds an arm rather than removing one; a type parameter cannot be a union
   member (DOC-SPEC 4). No case.

Out of scope: linearity of a maybe-resource `S` value itself (`let t = (s, s)`), deferred to #380;
a resource given to a non-resource `impl`'s parameter (#386); field access on an unbound value,
`make(files)?.w.finish()` (#390); a copied lambda parameter repeating the wrapped E0422 (#391).
The "message" position of rule 6 needs no new check: a message type that is a type parameter
without `Data` is already E0611, and one with `Data` is never a resource.

## Design

**Field-by-field finish (#294), `types/infer/linear.rs`.** When a method call with a `take`
receiver (`take_receivers`) or any other give-away names a field path `p.f1…fn`, walk the
prefixes from the root. The first prefix whose type is a `requires` type, and that is not `self`
inside a *named* method of that same type (one listed after `requires`, RS-12), is *finished
field by field*. In any other method `self` is held whole as RS-12 says, so `self.w.finish()` there
is finished field by field too, and so is `other.w.finish()` on a second `Inner` inside `done`. Instead of `lose`-ing the root:

- the routes are every give-away of a field path below the prefix: a `take self` call on it
  (`i.w.finish()`), a `defer` of one, a `let w = i.w`, a return or argument (`Ok(i.w)`); and
  taking the prefix apart with a pattern (`let Inner(w) = i`, `match i { Inner(w) => … }`);
- the field given away is marked moved (as a give-away of a field of a binding owned by its
  fields is today), and the `requires` prefix stays held (`live`), so it still needs its named
  method, a return or a give-away;
- at scope exit with no such fate, E0500 reports it, once, spanned at the first field give-away
  (`i.w`, `self.sink.w`) or the pattern that took it apart; the message names the value and its
  named methods. A pattern consumes the value whole, so its E0500 is certain at once;
- a later give-away of the whole prefix (its named method, `give(take i)`, a return) uses a value
  with a moved field: E0501, once per binding, as today's partial-move rule does. No E0500 then.

Inside `Outer.close`, `self` is held whole and finished field by field (RS-12), but `self.inner`
is a whole `Inner`: `self.inner.w.finish()` leaves `self.inner` held, and E0500 is reported for
`self.inner` at `self.inner.w` (or E0501 if `self.inner` is then given away). The message adds the
cause: "`i` is a `requires` value, so taking its field `w` does not finish it: finish it with
`done`" (wording is the builder's; code and span are fixed).

**Body uses of a resource-taking parameter (#355), `types/infer/capture.rs`.** The body-level
E0422 checks (a written type: `written_resource`; a collection literal; a `var`'s type; a
non-resource field's type argument; a call's type argument, `head_arg`) judge whether a type holds a resource. They
gain one case: a `Ty::Param(S)` counts as a resource there when `S` may take one under rule 6:
a parameter of the enclosing function or method for which `only_in_resources` holds, or a
parameter of a resource type's `impl` (`impl<T> Wrap<T> { fn m(self) -> Int { let xs: List<T> = [] … } }`).
If a std body breaks under this, the builder reports it rather than exempting it. A parameter bounded by `Data`, or used bare
anywhere in the signature, is unchanged. `Option<S>`, `Result<S, E>` and resource types' arguments
stay allowed, as for a resource. A call's type argument counts: `keep(take s)` with
`fn keep<U>(x: take U) -> List<U>` gives `U` a maybe-resource where `U` may not take one, E0422 at
the call as for a concrete resource. One E0422 per written type, expression or call, at its span. Message names why: "`S` may be a resource: every use
of it in `h`'s signature sits inside a resource type's arguments".

**Wrapped-call dedup (#312.1), `types/infer/wrapped.rs`.** Keyed on the call, not the type: when a
call's type argument reports E0422, the lambda parameters of that same call's arguments whose
types come from that type argument are recorded; `check_wrapped_calls` skips a method-call report
whose receiver is one of them. A direct `o.is_some()` elsewhere in the file still reports.

**Qualified pattern name (#312.3), `types/infer.rs` E0200 site.** `{name}` is printed as the file
writes it: for a std constructor, the pattern path's source text as written
(`json.Error`). An alias needs a clash (E0158), so no alias case.

## Errors and recovery

- E0500 / E0501 (#294): one per binding; the field give-away itself is never an error. A field
  given away twice still gives E0501 once.
- E0422 (#355): one per use site; no E0500/E0501 cascade from it.
- E0422 (#312.1): the method call no longer reports when the type argument did.
- No new codes.

## Spec gaps

- **RS-25 (#294):** the fate of a `requires` value whose field was given away outside its own
  named methods (including a second value of the type inside one, and `self` in a non-named
  method). Reading: it stays held (E0500 unless finished whole later, which is E0501). Keeps INV
  linearity: a value is never silently dropped.
- **STB-6 (#312.2):** a missing-arm fix that would name a variant of any module (std or package)
  the file has no qualifier for is dropped; the E0107 stays. Covers `Some(Red)` for a `c.Color`
  reached through `app.b`.
- **SL-38 (#355):** rule 6's list (collection, `var`, message, non-resource field, other type
  argument) applies to a resource-taking type parameter's uses inside the body, judged at the
  definition: a written type, a collection, a `var`, a non-resource field, a call's type argument.
  Covers a resource type `impl`'s parameters too (DOC-SPEC 6: no error from inside an instantiated body).
- **T-28 (#300):** `outside_grown`'s cap answers "edge" at `MAX_DEPTH` (instantiation cycles,
  next to T-27).

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| check/1230-required-not-finished (extended) | rejects | E0500 for `by_field`, `deferred`, `let_field`, `returned_field`, `destructured`, `matched`, `other` in `done`, `self` in non-named `Inner.other`; E0501 for `by_field_then_done`; `self.w.finish()` in `done` accepted (#294) |
| check/1420-nested-resource-fields (extended) | rejects | E0500 for `self.sink` in `Pipe.close`, at `self.sink.w` (#294) |
| check/0047-resource-param-in-body | accepts | `take Holder<T>` then `Holder.make(take x)` (#300 arm); `Option<S>`, `Result<S, Int>`, a tuple `(s, 1)`, `Wrap<S>` in a body; `Option<T>` in a resource `impl` (#355) |
| check/1139-resource-param-in-body | rejects | E0422 for `List<S>`, `var Option<S>`, `Plain<S>`, lambda `List<S>`, `[s]`, `List<T>` in a resource `impl`, `keep(take s)` (#355) |
| check/1469-std-wrapped-resource (extended) | rejects | one E0422 for the `gen(o, fn(p) { p.is_some() })` call; the existing direct `o.is_some()` reports unchanged (#312.1) |
| check/1153-std-pattern-qualified | rejects | E0200 message names `json.Error` (#312.3) |
| check/1154-std-unimported-match | rejects | E0107 on `Option<json.Value>` and `Option<c.Color>` from `app.b`, no fix (#312.2) |
| unit test in `inst_cycle.rs` | — | depth cap answers "edge" (#300) |

## Review

- spec-reviewer (design, 8aee3218): fix-then-ship — 1 BLOCKER (#300 callee) and 7 MAJOR folded into this note and the cases; double use of a maybe-resource deferred (#380); message route closed by E0611
- spec-reviewer (review, 44282e99): fix-then-ship — 1 MAJOR (nested and new-value patterns) and 2 MINOR fixed in 7c82d894; unbound values deferred (#390)
- rust-reviewer (review, 44282e99): fix-then-ship — 3 MAJOR and 2 MINOR fixed in 7c82d894; copied lambda parameter deferred (#391)

## As built

- #300(a): no program observes the `resource_head` arm. A callee whose parameter may take a
  resource is a resource type `impl`'s, which E0502 does not judge at the use, and `give(take x)`
  is now E0422 (SL-38). The arm stays; #300 closes without a case for it.
- The pattern route reports any `requires` constructor pattern at any depth, on a binding or a
  new value, once per `match`; an `is` pattern binds nothing and is not checked. The exemption is
  the top-level pattern on `self` in a named method of its own type.
- The wrapped dedup is keyed on the callee parameter's position: a lambda parameter is quiet only
  when its declared type is the reported type parameter (package callees only).
