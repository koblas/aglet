# 964: a capability stored by inference, or in a newtype

**Implements:** DOC-SPEC 6 "Type arguments", 8 "Second-class values"; INV-2. Issues #964, #973.
**Status:** built

## Scope
Closes two unsound accepts of `capability-storage-forbidden`. A call whose type argument is a
capability is excused from its report only when another report exists, and a newtype may not wrap a
second-class type. Checker only: no syntax, runtime or code generation change.

## Why the hole exists
`expected_second_class` excuses a type argument when a parameter's *resolved* type stores a
capability. In `pick([], io)` the call itself made `List<T>` a `List<Io>`, so it excuses itself.

## Design
All in `crates/agl-check/src/types/infer/capture.rs` and `infer.rs`.

**The judgement.** Each call's type argument `P` settled at a second-class type is judged in
`check_bound_uses`, after the walk, the uses inside a call before the call's own. It is reported
unless one of these holds:

1. it is written at the call. `sc_written` covers the parameters the written list gives, not an
   owner's parameter inferred beside them (`Box.pick2<Io>(clock, io)` still reports the owner's);
2. the call's expected type is written and the call's result mentions `P` (`sc_vars`, as today);
3. `brought(call, P, [])` below: an argument brought the capability in, reported already.

**Positions.** Evidence is about one position in a type, never about a whole type, so one reported
argument does not hide another's mistake (`both(([io], []), io, clock)` reports `Clock` too). A
position is a path: type argument *i*, tuple element *i*, a function type's result, its parameter *i*.

`brought(call, P, rest)`: for some parameter (or the receiver, against the type the method is
declared on) whose declared type has `P` at `q`, `has(arg, q + rest)` holds with `q + rest` not empty.
Empty means the argument is the capability itself. `call` is the asking call throughout.

**Stored at a path.** A written type *stores* a capability at `path` when it has a second-class type
there and the last step is a type argument or a tuple element. `fn(Io) -> Int` and `fn() -> Io` store
none and were never reported, so a named function given as `f: fn(T) -> Int` is no evidence for `T`.

`has(e, path)`: something in `e` reported the capability that is at `path` of `e`'s type.

| `e` | `has(e, path)` |
| --- | --- |
| Name with a written type (parameter, annotated `let`/`var`, constant, annotated closure parameter) | the written type stores one at `path` |
| Unannotated `let`/`var` name | `has(initializer, path)` |
| Name bound by a pattern or a `for` | `has` of the scrutinee or sequence at the matching position, the declared field types giving it. A position not worked out is false |
| Unannotated closure parameter | False when its closure is inside the asking call's arguments, since the asking call typed it. When the closure encloses the asking call, follow `path` in the typing call's parameter type: it stores one there, or it runs into the typing call's parameter `Q` with `rest` left. With nothing left, true: `Q` is second-class and judged itself. Otherwise `brought(typing call, Q, rest)`, the typing call now asking, so `run(io, [], fn(i, xs) { pick(xs, i) })` is `pick`'s report |
| Field, `.value` | the declared field type stores one at `path`; where `path` runs into the owner's parameter, `has(base, …)` at that parameter's position |
| List or tuple literal | `has` of an element at the rest of the path; at an element itself, only if `element_second_class` did report that element. During the walk a type may be open, as `[y]` for `y` of `for y in []` |
| `[]` | false |
| Call, constructor, or a generic function or constructor as a value | the declared result stores one at `path`; where `path` runs into parameter `Q` with `rest` left: `brought(e, Q, rest)`, or `rest` is empty and `e`'s `Q` *was reported*: judged and not excused, or written at the call, as in `same<Io>([])` |
| Closure | only through the result: at the result itself, true, for `closure_results` reports it; below it, `has` of a returned value |
| `if`, `match`, `select`, block, parentheses, `?` | `has` of a value leaf (`?` through the `Ok` argument) |
| Anything else | false: a gap costs a second report, not a hole |

Why no hole remains: every true ends at a written type, a report that was made, or a closure that
encloses the asking call. The first two are reports. The last points outward, to a type argument that is itself second-class and so judged, and the enclosing call
never takes evidence back through it: asked by that call, the parameter is false, and an inner call
excused by it was not reported, so it is false as well.

So `.or` in `[].first().or(io)` is excused by `first`, which has the one report, and
`feed(io, fn(xs) { xs.len() })` is reported at `feed` alone.

The walk is bounded in depth and memoized per (node, path, asking call), with one budget for a file,
so a nest of calls does not blow up. It runs only for a type argument settled at a second-class
type: a correct program pays nothing. Argument types re-recorded by `close_arg_join` are resolved, so no rule reads a node's
recorded type.

**Written expected types.** `reported(e)` takes any expected type with no type variable as written.
Written means an annotation, a declared result, or a declared parameter or field type. Not written:
the target of an assignment whose place gets the capability from an unannotated binding (`b =
Box.of(io)` after `var b = pick([], io)`; `h.b = Box.of(io)` where `h` is inferred and `b`'s type
comes through its owner's parameter), and a join's first value (`[b, Box.of(io)]`). One way is to put
a bound type variable at each such position when the `Expect` is made, since `has_var` already
means inferred.

Under an inferred expected type that already stores a capability, a call is reported only when it
supplies one itself: an argument *is* the capability at `P`, or is a function that returns it. `b = None`, `b = same([])` and `if c { o } else { None }`
store nothing themselves, and what gave the expectation its capability is judged on its own. That may
be no call at all (`for One(y) in xs { tick(y) }` over an empty `xs`), so when the file would otherwise
have no storage report, the first call excused this way keeps its own.

**After the first.** Inside a closure whose parameter got its capability in its own body
(`run(io, [], fn(i, mut xs) { xs.push(i) … xs.len() })`), the first call in source order asking about
that parameter's position (typing call, `Q`, `rest`) is reported and the later ones are excused by it.

**An argument with an error.** An argument that has an error of its own (an unknown name or member), or a
name whose written type does, excuses the call: which capability it would bring is not known.

**What goes.** `sc_args`, `closure_vars`, `BoundUse::result`, the `stored` set in
`check_bound_uses`, and the parameter loop of `expected_second_class` for second-class types. Its
resource half (`stores_maybe`, `type_arg_resource`) keeps its behaviour. An excused type argument's
bounds are not judged, whoever owns the parameter: the capability is the one mistake.

**Newtype.** In `written_second_class`, a second-class type directly under `NewtypeDef` is stored, as
under `Field`. A tuple, `Option` or generic argument inside a newtype is reported already.

## Errors and recovery
`capability-storage-forbidden` only. For a newtype it is at the wrapped type, and the message ends
"but not wrapped in a newtype"; the shared message keeps its text. A chain (`type B = new A`), a
record field of the newtype, its constructor and `.value` add nothing.

One report per root cause:
- `Box.all(cs, io)` with a written `cs: List<Io>`: one, at the parameter.
- `let a = call(fn() { io })`: one storage report, at the closure, beside the closure's
  `closure-capability-capture-forbidden`, a mistake of its own. Today `call` has a second.
- `[].contains(io)`: one, at `contains`, and no `type-data-not-satisfied`.

## Spec gaps
| Row | Question | Choice |
| --- | --- | --- |
| FL-27 | When is a call's second-class type argument already reported? | The rule above, by position. Amends FL-7 and FL-26, whose exceptions "until #964" end |
| FL-28 | Is the type a `let` or `var` infers a written expected type? | No. A capability stored again under it is reported again: each is a value to change |
| FL-29 | May a newtype wrap a second-class type? DOC-SPEC 8 lists a field, not a newtype | No. Section 10 makes a newtype plain data, stored freely, and 8 says nothing can smuggle authority into stored data. A function type that names one is not storage (as in a field), and a handle such as `Sender<Int>` may be wrapped |

## Conformance plan
| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/1623-capability-beside-empty-value` | rejects | #964's shapes in both parameter orders, nested empties, loops and matches over an empty value, later mistakes not hidden |
| `check/1657-capability-evidence-by-position` | rejects | the review's inputs: names from patterns, loops and closure parameters, `[y]`, one report per position, assignment through a field, a generic function as a value |
| `check/1658-capability-evidence-through-values`, `check/1660-capability-evidence-in-other-places` | rejects | each other kind of expression in the table |
| `check/1659-capability-reported-at-its-cause` | rejects | later uses in a closure, values that store none, arguments with errors |
| `check/1661-capability-from-function-under-inferred-type`, `check/1662-capability-type-with-no-value` | rejects | a function that returns a capability supplies one; a capability type argument with nothing else reported |
| `check/0177-plain-data-in-same-places` | accepts | the same places with plain data |
| `check/0175-empty-value-beside-plain-data` | accepts | the same shapes with plain data |
| `check/1651-capability-reported-once` | rejects | no second report beside a written type, a binding, an inline value, a closure |
| `check/1656-newtype-of-capability` | rejects | `new Net`, `new rand.Secure`, `new Task<Int>`, tuple, `Option`, generic at one, chain, field |
| `check/0176-newtype-of-storable` | accepts | `new Sender<Int>`, `new fn(Net) -> Int`, `new fn(Int) -> Net`, generic newtype at `Int` |

`check/1341` moves nothing. `check/1588`'s `bound_alone` changes code to
`capability-storage-forbidden`.

## Seen, not filed
- `let h = mk(tick)` with `fn mk<T>(f: fn(T) -> Int) -> fn(Box<T>) -> Int`, then `h(Box.of(io))`: one report, at `mk`. The callee's inferred parameter type reads as written, so `Box.of`'s waits until `mk`'s is fixed. As on `main`.
- After a first call excused by another argument (`eq2(cs, xs)`), a closure parameter's next use is reported too, and a second use of an unknown name has a storage report, since the name's own error is given once a file. Extra reports in programs already rejected.
- `Ok(Some(io))` returned as `Result<Option<Io>, String>` and `W(W(io))` as `W<W<Io>>` have two reports. As on `main`.

## Review
- spec-reviewer (design, d9a270d6): fix-then-ship. 2 BLOCKER (a name typed by the asking call, an
  element never reported) and 3 MAJOR (closure receivers, positions, assignment places) fixed in the
  note; 2 MINOR taken.
- spec-reviewer (design, round 2, 80041c67): fix-then-ship. 2 BLOCKER (a function type's position is
  not storage; a closure parameter whose capability is deeper than the typing call's own argument)
  and 1 MAJOR (a written type argument counts as reported) fixed in the note.
- spec-reviewer (review, c7532a51): fix-then-ship. No unsound accept in about 170 programs, no correct
  program newly rejected. 3 MAJOR second reports, 2 MINOR taken, 1 MINOR under *Seen, not filed*.
- rust-reviewer (review, c7532a51): fix-then-ship. No panic. 2 MAJOR (time on contrived files, uncovered
  arms) and 2 MINOR taken.
- spec-reviewer (review, round 2, 09b3574f): fix-then-ship. 1 BLOCKER: a function that returns a
  capability was excused under an inferred type. Fixed, with a backstop, and pinned in `check/1661`.
- rust-reviewer (review, round 2, 09b3574f): fix-then-ship. 1 MAJOR (one budget for the pass gave a
  report for each later call once spent) fixed: an answer already known costs a sixteenth.
