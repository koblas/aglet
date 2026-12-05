# 043: Resource rules — self-release, requires, lending, defer and scoped literals

**Implements:** DOC-SPEC (rev 412) 10 (Resources rules 1–8, a package's own resource types,
Defer, Cleanup after a failure), 5 (Closures, E0421), 14 (codes E0421, E0500–E0505).
**Pitfalls:** W-2. **Picks up:** #173 (RS-2). **Rulings:** #191 (RS-11, RS-12), #195 (RS-19). **Deferred:** #194. **Status:** built

## Scope

| In | Out (owner) |
| --- | --- |
| Self-release: E0500 only for a value that holds a type declaring `requires` | Running abandon actions and deferred calls (#175) |
| E0504 on `requires` names | `select` typing, E0620–E0623 (#174) |
| `defer` in the linearity pass: a deferred finishing call satisfies E0500 at normal exits | Bodies of generic package resource types whose parameter is used bare (`resource type Cell<T> = { x: T }`): stay E0422's (SL-29), #194 |
| Rule 7: a literal written directly as the argument of `Io.group`, `Io.within`, `Io.shielded` or `Group.spawn` may use a surrounding resource; lent if only used, taken if finished or given away, always taken by `spawn` | `isolate` and `task.each` stay E0421 (DOC-SPEC 16 says they do not lend) |
| Rule 8: a `let` or pattern binding of a resource may call a `mut self` method | |
| E0503 kept as built (design 025, FL-14); new cases for `defer` and literals | |
| Migrating cases that used a `foreign resource type` to test E0500: foreign types cannot declare `requires`, so they now self-release | |

## Design

**Which values must be finished.** `Env::holds_required(t)`, a new `Leaf::Required` in
`Env::holds`. Yes for:
- `stream.Writer` (the only std type with `requires`, kept in a `STD_REQUIRED` list that the
  existing `required_names_are_take_self_methods` unit test holds equal to the std text);
- a package type whose declaration has a `Requires` node;
- anything that holds one of these: a tuple element, `Option`/`Result` argument, a std resource
  head's argument (`Reader<W>` where `W` requires). A package resource type with such a field or
  payload must declare `requires` itself, or it is E0506 and answers No (RS-11, ruled #191).

No for a `foreign resource type` (its grammar has no `Requires`), a task, and every other
resource. `holds_linear` stays as is: it decides what is tracked (E0501, E0503); `holds_required`
decides what E0500 reports.

**Linearity pass (`infer/linear.rs`).**
- `Owned.linear` becomes `must`: `holds_required == Yes`. `leave` and `dropped` (`_`, `..`) report
  E0500 only for `must` slots. Every resource is still tracked, so E0501 and E0503 are unchanged.
- `own` does not split a value whose own type declares `requires`: finishing `t.conn` is not
  finishing a `Tx`. `self` in a `take self` method is still split by its resource fields, each
  required or not by its own type.
- A `take self` call of any method of the value gives it away (RS-12): the obligation moves into
  that method. Inside a `take self` method of a `requires` type that the list does not name,
  `self` is held whole, so it must call a named method, return `self` or give it away; a
  no-op `fn drop_it(take self) {}` is E0500. A named method finishes `self` field by field.
- **Defer.** Each block scope keeps its `DeferStmt` calls in order. At the `defer` itself
  nothing is walked. At every normal exit of the block, its deferred calls are walked as plain
  calls, last first, against the state at that exit: at its end (before `leave`), and at a
  `return` (after its value) or a `break`/`continue` for every block that exit leaves, innermost
  first. `?`, traps and `todo` run none (rule 5). This is the spec's order, so it covers:
  - reads after a `defer` (`defer out.finish()?` then `out.write(…)?`): fine;
  - a give-away after a `defer` (`defer w.finish()` then `consume(take w)`): E0501 at the
    deferred call's use of `w`, related "given away here" (RS-13);
  - `return w` after `defer w.finish()`: E0501 the same way;
  - `defer r.copy_to(w)?` then `defer w.finish()?`: the later `defer` runs first, so `copy_to`
    then reads a finished `w`: E0501. Written the other way round it is fine;
  - a lent resource's finish deferred: E0503 at the deferred call (once per binding);
  - a `defer` inside an `if` branch runs when that branch's block ends, so the join with the
    other branch reports E0500 as a call there would;
  - in a loop body, once per iteration (the loop's two passes find a deferred finish of an outer
    resource the second time round, E0501).
  A deferred call's arguments are evaluated when it runs, at the exit (RS-17), the plain reading
  of "the call runs when the enclosing block exits"; #175 runs it so.
- **Scoped literals.** The type pass records `scoped: HashMap<lambda, Spawn | Run>` when a std
  call resolves to `Io.group`/`within`/`shielded` (Run) or `Group.spawn` (Spawn) and the argument
  is a `Lambda` node (no parentheses: "written directly").
  - In the enclosing flow, a scoped `Lambda` is a use of each tracked binding it captures (any
    name inside it resolving to an owned or lent binding of this flow, `self` included): Move for
    Spawn; for Run, Move when the literal gives it away on some path, else Read. So the outer name
    is dead after a literal that finishes it, a lent one finished inside is E0503 at the use, and
    an owned required one only read inside still needs finishing outside.
  - Whether a Run literal gives a capture away is a silent walk (`report = false`) of the literal
    with every captured resource owned, collecting the bindings any `Move` touched. Cached per
    literal.
  - The literal's own walk owns the captures it takes (all of them for Spawn), so E0500 and
    E0501 apply inside it; a capture it only reads is not tracked there. `key()` returns a
    captured binding only when this walk owns it.
- **E0421 (`capture.rs`).** `report_capture` skips E0421 when every `Lambda` between the use and
  the binding is a scoped literal. E0441 is unchanged.

**Rule 8.** "A `let` binding of a resource may call a `mut self` method, because a resource has
exactly one owner." Ownership is the linearity pass's, so the type pass does not decide it:
`mut_receiver_at` holds back an E0400 whose frozen root is a local binding (not a parameter)
when the receiver's type is a resource, in `lin.held_e0400` keyed by the receiver. The
linearity pass drops one when the receiver's root is a binding it owns at that call (`place`
finds it: a `let` of an owned value, a pattern part of one, a capture a scoped literal takes) and
emits the rest after its walk. So a pattern part of a lent value (`match m { Some(r) =>
r.fill(…) }`, `m` a read parameter), a lent capture, and a read parameter keep E0400 (RS-14).

**E0504 (new `types/requires.rs`, called beside `receivers::check_file`).** For each `TypeDecl`
with a `Requires` node:
- not a `resource` type: one E0504 on the `Requires` node, with a review fix adding `resource`;
  `receivers` reports no E0502 on such a type's `take self` methods (RS-20);
- otherwise each name that is not a method of the type, inherent or from its own `impl I for T`
  (RS-21), with a `take self` receiver:
  E0504 on the name (unknown method; or a method taking `self`/`mut self`, with a related span
  at its receiver);
- a name listed twice: E0504 on the second, safe fix deleting `| name` (RS-15).

E0504 is registered in `codes.rs` (`requires-not-finishing`).

**Messages.** E0500's message names what finishes the type when it is a direct `requires` type
("`out` (`stream.Writer<fs.File>`) must be finished with `finish` on every path that leaves
normally: call it, `defer` it, return it, or pass it on with `take`"), and the generic form for a
holder.

## Errors and recovery

| Input | Diagnostic | Not also |
| --- | --- | --- |
| Unfinished `Writer` at scope end / `return` | E0500 once per binding | Nothing for an unfinished `Reader`, `Listener`, foreign type |
| `defer w.finish()?` then `w.write(…)?` | none | |
| `defer w.finish()?` then `consume(take w)` | E0501 at the deferred call's `w`, related at `take w` | E0500 |
| `defer w.finish()` (no `?`) | E0330, the `Result` is unused | |
| `defer h.close()` with `h` lent | E0503 | E0500 |
| `io.shielded(d, fn(i) { tx.rollback().ok() })` | none; `tx` dead after | E0421 |
| `f(fn() { r.finish() })` (ordinary call) | E0421 | E0500 for `r` inside or outside (its fate is unknown: the capture is lost) |
| `g.spawn(fn(t) { w.write(…) })`, `w` a Writer | E0500 inside the literal | E0501 outside unless used again |
| `requires nope` on a resource type | E0504 per bad name | E0502 |
| `requires x` on a plain type | one E0504 | per-name E0504 |

## Records and bookkeeping

- Breaking: E0504 rejects `requires` on a plain type or naming a non-`take self` method, which
  `main` accepts (RS-1). Title `feat(check)!:` with a `BREAKING CHANGE:` footer.
- Superseded: SL-35, RS-9's `#173` (the not-built `defer` message points at #175), design 041's
  "Out" rows for #173, the `(#173)` comments in `check/0072`, `0081`, `0084`.
- `agl explain` texts for E0500 (self-release) and E0504 (new), E0421 (scoped literals).
- Each expected file that loses an E0500 is read to confirm the loss is self-release.

## Spec gaps

- **RS-11** A package resource type without `requires` holding a `requires` field (§10's own
  `Upload = { out: stream.Writer<fs.File>, name: String }`). Rule 4 says a type that can lose
  data says so in its declaration, but abandoning `Upload` abandons `out` unflushed. Reading: the
  holder must be finished too. **Ruled (#191, rev 423):** the holder declares `requires`
  itself, or it is E0506 at its name; a tuple, `Option` or `Result` carries the obligation with
  no declaration.
- **RS-12** A `take self` method not in the `requires` list: a call to it gives the value away,
  and inside it `self` is held whole, so the method must finish it with a named method, return
  it or give it away. **Ruled (#191), as built.**
- **RS-13** Give-away of a resource whose finish is deferred: E0501.
- **RS-14** Rule 8 covers `let` and pattern bindings only; a read parameter calling `mut self` is
  still E0400 (rule 1: it is lent).
- **RS-15** A repeated `requires` name (RS-2 of design 039): E0504 with a safe fix.
- **RS-17** A deferred call's arguments are evaluated when it runs, at the block's exit.
- **RS-18** A deferred call's value: E0330 for a `Result`, task or resource (no `let _ =` fix);
  a plain value is dropped, so `defer r.copy_to(w)?` and `defer io.shielded(…)` type.
- **RS-19** A lent `Task` finished (`fn wait(t: Task<Int>) { t.join() }`). **Ruled (#195, rev
  423): E0503**, removing FL-14's exemption for tasks.
- **RS-20, RS-21, RS-22**: E0504 on a plain type, methods from an `impl I for T`, and what
  counts as a scoped literal (decisions).
- **RS-16** The open item's case-by-case check (DOC-SPEC 16) against E0500–E0503, below.

### Case-by-case check (DOC-SPEC 16 open item)

| Feature | E0500 | E0501 | E0502 | E0503 | Conflict? |
| --- | --- | --- | --- | --- | --- |
| Self-release | Narrowed to `requires` holders; `_` and `..` on a non-required resource now drop it legally | Unchanged: a released-then-used name cannot occur, release is at scope end | n/a | Unchanged | No |
| Resource type argument | `Writer<K>` requires regardless of `K`; `Reader<W>` with a required `W` must be finished (RS-11 reading) | A `take` of the head moves its arguments with it | n/a | A lent `Reader<S>` cannot be finished | Only RS-11 |
| `mut self` | n/a | n/a | n/a | A lent resource may call `self` methods; `mut self` on it is E0400, not E0503 (RS-14) | No |
| `Task` | n/a (a task is its group's) | `join`/`cancel` take it | n/a | A lent task joined or cancelled is E0503 | RS-19, #195 |
| Literal lending | A required capture only read in a Run literal stays the outer's to finish; Spawn takes it, so the literal must finish it | Outer name dead after a taking literal; Spawn always takes | n/a | A lent capture finished in the literal is E0503 at the use | No |

## Conformance plan

| Case | A/R | Pins |
| --- | --- | --- |
| `check/0095-self-release` | A | Reader, Listener, foreign type, `_` of a reader all left unfinished |
| `check/0096-requires-finished` | A | Writer and package `requires` type finished, returned, taken, finished by an unlisted `take self` method (RS-12), each `requires` name a `take self` method |
| `check/0097-defer-finishes` | A | §10 `save` and `copy_file`; defer then reads; defer in a loop body per iteration |
| `check/0098-scoped-literal` | A | §10 `shielded` rollback; `group` lending; `spawn` taking and finishing |
| `check/0099-let-mut-self` | A | rule 8: `let r = …; r.fill(mut b, max: 8)`; package resource `mut self` |
| `check/1230-required-not-finished` | R | E0500 on Writer, package `requires`, holder (RS-11), tuple element, `_` of a writer |
| `check/1231-requires-not-method` | R | E0504: unknown, `self` receiver, plain type, repeated name (RS-15) |
| `check/1232-defer-misuse` | R | E0501 after defer (RS-13), `return w` after defer, defers in the wrong order, E0503 defer of lent, defer in one branch only (E0500), `defer w.finish()` without `?` (E0330), `defer …?` whose error does not fit the result (existing `?` code) |
| `check/1233-literal-capture` | R | E0421 ordinary call and `isolate`, nested non-scoped literal inside `group`; E0503 lent finished inside; E0500 inside a `spawn` literal; E0501 after taking literal; a `group` literal holding a `spawn` that takes the capture counts as taking it |
| `check/1234-lent-mut-self` | R | E0400 on a read parameter's `mut self`, and on a pattern part of a lent value (RS-14) |
| Existing E0500 cases (`1155`, `1157`, `1156`, `1186`, …) | R | Migrated to `resource type Handle requires close = { fd: Int }` so they keep testing the flow analysis |

The plan grew at design review: `task.each` and a `let`-bound literal (E0421), a `spawn` that
reads a lent capture (E0503), `Option` holders (accepting and rejecting), `drop_it`, a `take`
parameter calling `mut self`, a lent capture calling it, a `defer` that carries a scoped
literal, `?`/`todo` exits (rule 5), an `impl stream.Sink` `finish` named by `requires`, and
`let _ = w` (E0331 alone). §10's `sql.Tx` example is rebuilt in `0098` as a package
`resource type Tx requires commit | rollback`, since there is no std `sql`. Existing E0500 cases
(`1151`, `1155`, `1157`) declare `Handle` with `requires close`; `1188`'s `spawn` capture is now
E0501 after the call.

## Review

- spec-reviewer (design, 4fda2e1): fix-then-ship. 7 MAJOR fixed: an `impl I for T` method may
  be named (RS-21); RS-12 made strict inside unlisted methods; rule 8 for owned `take`
  parameters and lent captures pinned (RS-14); E0502 suppressed beside E0504 (RS-20); RS-18
  narrowed to risky values; the Task question raised (#195); missing cases added. MINORs folded
  in: the `Reader.over` hiding question went into #191, and E0331 for `let _ = w`, RS-15's
  reasoning and the 0098 note are done.
- spec-reviewer (review, 2ab587c): fix-then-ship. BLOCKER fixed: copying a plain field out of a
  `requires` value (`let _ = tx.id`) no longer drops its obligation (RS-12). MAJOR fixed: a
  closure capture with E0421 gets no E0500 as well, nor one beside a callee that did not resolve
  (RS-23). MINORs: RS-17, RS-19, `mut self` E0504 and `defer` with `break` now pinned; messages
  and RS-11 coverage deferred (#197); the IMP-12/D-18 conflict raised (#198).
- rust-reviewer (review, 2ab587c): fix-then-ship. BLOCKER fixed: `return` or `break` inside a
  deferred call's argument hung the checker (`run_defers` re-entry). MINORs fixed: `held_mut` is a
  map; the `requires` name scan is shared. Regression cases added in 0097 and 1232.
- Rulings #191, #195 and #198 (DOC-SPEC rev 423, handoff notes rev 110) folded in afterwards:
  E0506 for a resource type holding a `requires` value without declaring it (cases 0100, 1235),
  a lent task joined or cancelled is E0503, and the RS-12 and RS-24 readings stand as built.
