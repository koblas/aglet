# 025: Flow checks

**Implements:** DOC-SPEC 5 (E0410, closures: E0420, E0441), 7 (E0107, E0108, E0110, E0112),
8 (second-class values: E0440, E0441), 10 (resources: E0421, E0500, E0501), 15 build step 4.
**Pitfalls:** IMP-8, IMP-12, IMP-13, IMP-22. **Picks up:** #54, #41 (CHK-2: E0112). **Status:** A, B and C built

## Scope

One note, three PRs, split by the machinery each code needs (design review r1 moved linearity
out of B):

| PR | Codes | Machinery |
| --- | --- | --- |
| **A: patterns and exits** | E0107, E0108, E0110, E0112 | The type pass's patterns and `Never` typing. Cases 0041–0049, 1121–1139 |
| **B: captures and storage** | E0410, E0420, E0421, E0440, E0441 | One capture analysis (E0420, E0421, E0441 ask the same "free variable of a closure" question), the second-class and resource predicates. Cases 0050–0059, 1140–1154 |
| **C: linearity** | E0500, E0501 | A path walk over each body. Cases 0060–0069, 1155–1169 |

B and C are stacked on A's branch. **Not taken: #46** (UN-9, `main`'s shape). DOC-SPEC 3 states the
shape but assigns no code to a wrong one, so it needs a ruling, not a flow check.

Left to later work (`deferred` issues): E0500/E0501 on std resources (`fs.File`, `net.Conn`:
their methods are not modelled, so every use is an unknown callee and the walk stays silent, #50);
Task's `join` and `cancel` (#74); resource fields of nested records (#75). E0440 on every
inferred type argument is in B (FL-7), so nothing is left of it.

## Design: PR A

All of A lives in the type pass (`types/infer.rs`), in a new `types/infer/exhaust.rs`.

**E0107 / E0108, `match`.** When a `MatchExpr` leaves, its scrutinee type (kid 0, resolved) and
its arm patterns go to a usefulness check (Maranget's algorithm) over a small pattern space:

```rust
enum Space { Wild, Ctor { key: Key, args: Vec<Space> }, Int(i128, i128), Opaque }
enum Key { Variant(Rc<str>), Tuple, Unit, Bool(bool), Str(Rc<str>), Member(Ty), Record }
```

- Constructors come from the type: `Bool` (`true`, `false`); `Option`, `Result`, prelude sums
  (`Ordering`, `TrapKind`, decision N-24) and package sums (variants, with their field types
  through `Env::pkg_ctor`/`prelude_ctor`); a record, newtype, tuple or `()` (one constructor);
  an error union (each member, matched by `e is T`; `e` alone, or a bare name, is `Wild`).
  When the type is not known (`Unknown`, as for most std results), the constructors the arms
  name decide, as for E0109 (design 009): `match xs.get(0) { Some(v) => v, }` is E0107.
- Sized integer types are intervals: literals and `a..=b` / `a..b` split `int_range`, so
  `0..=127` and `-128..=-1` cover `Int8`. An integer refinement uses its declared range within
  its base's (`type Percent = Int in 0..=100`; `Natural`, `Positive`, `Byte`); a refinement of
  another form, or a bound that is not an integer literal, is unknown. `String` and `Bytes` literals are constructors of an
  infinite type: only a `Wild` row completes them. `Float` has no literal patterns.
- A constructor sub-pattern list is read as `pattern.rs` reads it (positional for one field,
  field patterns for two or more, `..` filling the rest with `Wild`).
- **Unknown stays silent.** An integer or `is` column of unknown type, a refinement that is not
  an integer range, a pattern of another type than its column's, or a constructor that does not
  resolve sets a flag that suppresses E0107 for the
  match; it is treated as an open signature, which never makes an arm look unreachable, so E0108
  is still sound. A match whose patterns already got a diagnostic (E0200, E0199, E0197, …) gets
  neither code. A step budget (50 000) and a recursion cap (256 columns) bound the check; a match past either is E0107 "too large to check", never accepted unchecked (FL-9, #68).
- **E0107** spans the whole `match`, as DOC-SPEC 14's example does: "match does not cover
  `Some(Equal)` or `Some(Greater)`" (up to three cases, "or n more"), with a related span at the
  first missing variant declared in this file. Every uncovered case is listed, split as deep as
  the types list constructors, so a nested sum is spelled out, never hidden under `_`. The fix,
  **safe**, inserts one arm per case before the closing `}`, at the last arm's indentation, with
  `todo` bodies and patterns that bind nothing: `V`, `V(p)`, `V(field: p, ..)` (PM-7) or
  `V(first: _, ..)`, tuples spelled out, and `_` only where no pattern can spell the case (an
  interval, a string, a union member: `Err(_)`, or `_` for a bare union). An arm the inserted arms
  before it already cover is left out, so none is unreachable. A variant of another module is
  written through the file's qualifier. No fix when the `}` is on an arm's line, when the match
  has no arms, or past 32 cases (nor for a match past the step budget or the recursion cap).
- **E0108** at each arm's pattern that is not useful against the arms above it: "this arm is never
  reached: the arms above cover every value it matches". Review fix: remove the arm (it can leave
  an import or a binding unused, so it is not safe).

**E0110, `while let`.** The pattern must be `Some(p)` (unqualified, the prelude's) with an
irrefutable `p` (IMP-22). Otherwise E0110 at the pattern, or at `p` when only `p` can fail, and
the pattern is bound against `Unknown`, so no E0200 follows from the same mistake. No fix: the
rewrite to a `match` loop is not mechanical. An `Option` scrutinee is still E0200's when the value
is not an `Option` (a second mistake).

**E0112, `guard … else`.** When the else block's type is not `Never`, E0112 at the `else`
keyword: "this `else` block can fall through; it must end in
`return`, `break`, `continue` or a trap". No fix. Reading: type-based, as DOC-SPEC 7 says ("the
`else` block has type `Never`"), with no control-flow graph. Two `Never` gaps close with it: an
`if`/`else` and a `match` with arms in statement position whose branches are all `Never` now
type `Never` (they typed `()`), so `else { if c { return 1 } else { return 2 } }` is accepted;
and a written `Never` result type lowers to `Never`, so a call of `fn stop() -> Never` or
`t.fail(…)` ends the block. A `while` loop is never `Never`, even `while true`. A block whose tail
is `Unknown` is judged only when a std value made it so (`io.log.warn(…)`); an `Unknown` from an
earlier error (`else { nope(1) }`, E0199) gets no E0112. A forgotten `return`
(`else problem { Err(problem) }`) is E0112 alone: the block expects no value, so no E0330.

## Design: PR B

**Captures.** The scope walk already counts lambdas. Each binding records the lambda depth it was
bound at; a `NameExpr` resolving to a binding of a smaller depth is a capture, kept in
`Resolved::captures` (node → binding id). `self` is a capture inside a closure in a method.

- **E0420** at the root of an assignment, a `mut` argument, or a `mut self` call's receiver,
  when the root is a captured `var`, `mut` parameter or `mut self` (decisions T-12, MC-5 already
  leave these to E0420). The receiver case goes through the same route as 008e's `frozen`: the
  scope walk records the captured root, and the type pass reports once it knows the method takes
  `mut self`.
- **E0441** at the first use of each captured binding (per closure) whose type is second-class:
  a capability (`Io`, `Clock`, `Net`, `Fs`, `Rand`, `Env`, `Proc`, `Console`, `Log`, `Group`,
  `Test`) or a `Task`. **E0421** at the first use of a captured binding whose type holds a
  resource and is not second-class (a `Task` is E0441's only). Only a definite `Yes`.

**E0440**, reported once where the storage is introduced: a written type that puts a second-class
type in a type argument (`List<Io>`, `Result<Io, E>`, `Sender<Task<Int>>`), a tuple type, or a
field (any written type in a package file; a function type's parameters and result are not
storage); a `var` whose type is second-class; a tuple or list expression element typed
second-class; and an argument typed second-class whose parameter's declared type is a bare type
parameter (`Some(io)`, `Ok(io)`, `identity(io)`). A closure capture of a binding that got E0440
gets no E0441.

**E0410.** For each call: the receiver (as `mut` when the method takes `mut self`, `take` when it
takes `take self`, else read) and each argument. A `mut` argument contributes its place's root binding; a read argument contributes
its root only when the argument is itself a place (a name or field path), since a computed value
such as `xs.len()` is not the variable. A root that is `mut` in one position and present in
another is E0410 at the later one, naming the earlier. Judged by root, so `f(mut p.a, mut p.b)` is
E0410: DOC-SPEC 5 says "the same variable" (ruled in #66). A `take` position overlaps a read or a
`mut` one, but not another `take`, which is E0501's (ruled in #73, FL-4).

**E0422** (ruled in #67 and #78, spec revs 293 and 295). At a written generic type other than
`Option` and `Result` whose type arguments hold a resource (lowered in the scope of its item, the
outer one when nested), at a field holding one in a type not declared `resource`, at a call's
inferred type argument holding one (not `Some`, `Ok`, `Err`, nor one a reported type decides),
at a `var` whose value holds one, and at a list literal's element unless the written expected
type was reported. A value that holds a second-class one is E0440's. A tuple may hold one.

**E0440 at a closure's result** (ruled in #70). Each closure's result type is kept and judged
after the walk; a second-class one is E0440 at the closure's `fn`.

Not in B: rule 2 (finishing methods and an abandon action, no code); the channel-message sites of
E0440 beyond a written `Sender<Io>` and of E0422, which wait on the channel methods (#50);
derived capabilities (`let c = io.clock` types `Unknown`, so a closure capturing `c` gets no
E0441) and a captured `var` changed through a std method (`xs.push(k)`, no E0420), both waiting
on std signatures (#50). Cascades pinned in B: a nested closure reports E0441 once, at the outer
closure's capture; `let xs: List<Io> = [io]` is E0440 at the annotation only; `f(mut x, mut x)`
with `let x` is E0400 and E0410 (FL-4); a captured `var` holding a capability is E0440 and E0441
(FL-7).

## Design: PR C

**E0500 / E0501, linearity** (IMP-12). `types/infer/linear.rs` walks each function and closure
body once the file is typed (`Walk::linearity`). The type pass records what it needs in
`linear::Facts`: each function's receiver and whether its result is not `()`, the receivers of
method calls with a known signature and those taking `take self`, the calls with a known
callee, those returning `Never`, the constructor callees, and each wildcard pattern's type.

- **Owned** (FL-13): a `let`, pattern or guard-`else` binding of an owned value (an owned
  binding, or a new value such as a call) whose type holds a resource or a task, a `take`
  parameter, and `self` in a `take self` method. A record is owned by its resource fields
  (`t.a`, `self.file`), each a slot of its own; a sum, `Option` or tuple whole. A lent value (a
  parameter without `take`, a read or `mut` `self`, a part a pattern binds of one) is recorded
  as lent, not owned: giving it away is E0503 (FL-14, ruled in #72). A foreign
  resource's own `take self` method finishes it. `Task` follows rule 1 only (`holds_linear`, a
  new `Leaf::Linear`, excludes it): E0501, no E0500.
- **State** per owned binding and path: *live*, *gone* (with the span of the give-away) and
  *lost*, joined where paths meet. E0500 when a path leaves with *live*; E0501 at a use with
  *gone*.
- **Gone by:** `take x`; a `take self` call on `x`; `x` as a value that is returned, a block's
  value where that value is used, bound (`let y = x`), assigned, stored in a tuple, list or
  constructor (`Some(x)`, `Upload(file: x, …)`), or matched (the arms own what they bind).
- **Lost** (FL-13) only where modes are unknown: a std method on it (`f.flush()`, #50), an
  argument of a call whose callee is unknown, a field of it given away. A package callee is
  always known, so a lend leaves it held.
- **A call's give-aways** (`take` places, constructor arguments, a `take self` receiver) happen
  after all its arguments are read: `f(take h, h.size())` is accepted, `f(r, b: take r)` is
  B's E0410 (ruled in #73), and a call with E0410 reports no E0501 or E0503 (FL-15).
- **E0503** (ruled in #72): a give-away of a place rooted at a lent binding whose type holds a
  resource; once per binding, with a `review` fix that takes the parameter with `take`. A
  scrutinee, `let _ =`, a destructuring `let`, a `var` and a list element unpack instead
  (E0331 and E0422 own the last three). A collection binding is E0422's and is not owned.
- **Leaving:** a block's end, `return`, and `break`/`continue` for the loop's own bindings
  check what is held; `?`, `todo`, `assert false` and a call returning `Never` abandon (rule 4).
- **Loops** (FL-12): the body is walked once silently to find what it gives away on paths that
  reach its end or `continue`, then again from the joined state, reporting. Control flow never
  depends on the state, so one silent pass suffices, and nested loops cost one extra pass per
  level, not one per path.
- **Never gives up:** expressions are walked with an explicit stack, an `else if` chain as a
  loop; only constructs that open a block recurse, and the parser bounds their nesting (E0059).
- `let (a, _) = two()` and `Some(_) =>` drop a resource through `_`: E0500 at the `_`.
- Cascades (FL-6): an unused resource binding is E0161 only, its fix to `_` `review`; `let _ = r` is E0331 only; a
  binding that got E0501 gets no E0500; E0500 once per binding.

## Errors and recovery

No code here stops the pass. Every report is one per root cause: E0107 once per match; E0108 once
per arm; E0110 replaces the E0200 its pattern would give; E0112 once per guard; E0440 at the site
of introduction only; E0441 and E0421 once per binding per closure; E0500 once per binding.

## Spec gaps

| Id | Question | Reading |
| --- | --- | --- |
| FL-1 | E0107 over a refinement | Its declared integer range; silent for any other refinement |
| FL-2 | What ends a guard's `else` | Its type: `Never` from `return`, `break`, `continue`, `todo`, `assert false`, a call of a function whose result is `Never` (`t.fail`), and an `if`/`match` whose branches all are. `while true` is not `Never`. An `Unknown` tail is judged only when it comes from a std value |
| FL-3 | The E0107 fix's arm text, and its span | Arms bind nothing (`_`, `todo`), so no E0161; the span is the whole match. DOC-SPEC 14's own fix `Backordered(eta) => todo` leaves `eta` unused (E0161): ruled in #65, spec rev 293 now writes `Backordered(_) => todo` |
| FL-4 | E0410: disjoint fields; computed read arguments; `take` | By root; only place arguments count; `take` overlaps a read or a `mut` (ruled in #66 and #73) |
| FL-5 | A resource in a `var`, a collection or a message | E0422 (ruled in #67); messages wait on #50 |
| FL-6 | Unused resource binding: E0161 or E0500 | E0161; `let _ = r` E0331; E0501 hides E0500 |
| FL-12 | E0500/E0501 across a loop | One silent pass, then a reporting pass from the joined state |
| FL-13 | Where a resource's fate is unknown | Only an unmodelled (std) callee or method; a package callee never loses it |
| FL-7 | `Test` as second-class | Yes: DOC-SPEC 14/E0800 call it a capability |
| FL-11 | A closure returning a capability; a capability as a message | E0440 at the closure (ruled in #70); messages wait on #50 |
| FL-8 | E0107 when the scrutinee's type is unknown | The arms' constructors decide, as E0109's refutability does |
| FL-9 | A match too large to check | 50 000 steps and 256 columns per match, then E0107 "too large to check", no fix (ruled in #68, rev 293); past 32 uncovered cases the diagnostic has no fix |
| FL-10 | Values that do not exist | A constructor with a `Never` field holds no value; an arm matching no value of the type is E0108; strings compare by value |

## Conformance plan

PR A (built): `check/0041-match-exhaustive` (sums, `Option`, `Result`, `Bool`, tuples, int
intervals, refinements, union members, `TrapKind`); `0042-while-let-some`;
`0043-guard-else-never` (`return`, `break`, `continue`, `todo`, `assert false`, `if`/`else` and
`match` whose branches all leave, a `-> Never` call, `t.fail`); `1121-match-not-exhaustive`
(safe fix re-checked: multi-field variants, another module's variants, nested sums spelled out,
tuples, intervals, a bare union); `1122-match-not-exhaustive-nested`; `1123-match-union-members`;
`1124-match-unreachable-arm` (wildcard, repeat, tuples, intervals, strings, a repeated `is`);
`1125-match-unknown-scrutinee` (E0107 by constructors, silence for unknown ints and unresolved
constructors); `1126-while-let-not-some`; `1127-guard-else-falls-through` (including the E0199
and forgotten-`return` cascades).

PR B: accepting `0050-closure-captures` (plain values, handles, a capability or resource received
as a parameter), `0051-second-class-ok`, `0052-mut-arguments-ok`; rejecting `1140-overlapping-mut`
(with `v.merge(v)`, and a read receiver with a `mut` argument), `1141-captured-assignment` (with
a captured `var` receiver), `1142-closure-captures-resource`, one case per E0440 site
(`1143`–`1148`: type argument, field, tuple element, `var`, list element, generic argument),
`1149-closure-captures-capability`, `1150-capture-cascades`.

PR C: `0060-resource-finished`; `1155-resource-not-finished` (including a `break` path and a
one-branch finish), `1156-used-after-take`, `1157-resource-cascades` (E0161, E0331, E0501 without
E0500).

## Review

- spec-reviewer (design, r1): fix-then-ship — 13 MAJOR resolved in this note (A built to it);
  MINOR: linearity split into PR C; cascade and coverage cases added to the plan.
- spec-reviewer (review A, b5e0d34): fix-then-ship — 3 MAJOR fixed (arms matching no value,
  strings by value, `Never` fields: FL-10); MINOR fixed: closed intervals and qualified names in
  the message, union `_` fix is `review`, nested sums spelled out, decisions pinned. Plus a
  peer finding: a match the check cannot finish is E0107, not accepted (FL-9, #68).
- spec-reviewer (review A r2, 26a72d4): fix-then-ship — 2 MAJOR fixed (a sum no arm splits is
  listed one level deep, so recursive sums stay finite; a `Never` column matches nothing, so
  `Ok(_)` on `Result<Never, F>` is E0108); MINOR (`e is T` needs `e` used) recorded in FL-3.
- rust-reviewer (review A, b5e0d34): fix-then-ship — BLOCKER (stack overflow on a wide tuple)
  and 3 MAJOR fixed (recursion cap, cached variants, default matrix, cases 1128 and 1129);
  MINOR fixed: no fix after the budget, empty match lists variants, one `keys` helper, `Some`
  resolved in `while let`. Not pinned: no fix offered on a one-line match (`agl fmt` never
  writes one).
- spec-reviewer (review B, 34df628): fix-then-ship — 6 MAJOR fixed (a nested generic call is
  judged; a written result or argument type suppresses the call's E0440; E0440 no longer hides
  E0441, nor E0400 E0410; the receiver path agrees with the arguments; FL-5 pinned; FL-11 to
  `ruling` #70); MINOR fixed: a local type named like a capability, E0410's title; the std
  `xs.push` gap noted on #50.
- rust-reviewer (review B, 34df628): fix-then-ship — 5 MAJOR fixed (elements under an inferred
  expected type, `self` captures, the `Ok(io)` double report, the E0800 scan, the untested
  branches pinned); MINOR fixed: dead map and receiver check, lazy capture name, the closure's
  first token, one closure stack in the scope walk. Kept: E0440 and E0441 at one `io` stored in a
  tuple inside a closure are two mistakes.
- spec-reviewer (review B r2, 73ca592): fix-then-ship — 2 MAJOR fixed (E0410 skips only a
  captured or closure `self` root, not the whole call; E0440 suppression is per type parameter,
  not per call or statement); MINOR fixed: FL-7 reworded, both pinned in `check/1140` and
  `check/1143`.
- spec-reviewer (review C, 543e3ed): fix-then-ship — 7 MAJOR fixed (a lent scrutinee's parts
  are lent; a record is owned field by field; a sum's `take self` owns `self` whole; a guard's
  `else` binding is owned; `assert false` abandons; E0161's fix to `_` on a resource is
  `review`); 2 MAJOR to `ruling` (finishing a lent resource #72, lend and take in one call #73);
  MINOR fixed: the loop's repeated give-away labelled, coverage cases; Task methods deferred
  (#74).
- rust-reviewer (review C, 543e3ed): fix-then-ship — 2 MAJOR fixed (`_` on a lent value; cases
  for `else if`, `guard`, `continue`, `while let`, stores, `Never` calls); MINOR fixed: the dead
  arm-guard branch, one closing-brace helper, no state clone at jumps, E0161 spans built once,
  one `place` lookup, the `let _` side effect. Kept: one report per binding across E0500 and
  E0501 (FL-6).
- spec-reviewer (review C r2, c847715): fix-then-ship — 3 MAJOR fixed (a record with no
  resource field finishes on entry; `..` skipping a resource field is E0500; a branch value of
  lent parts is lent); MINOR: nested record fields deferred (#75), cases added.
- rust-reviewer (review C r2, c847715): fix-then-ship — 1 MAJOR fixed (a record owned by its
  fields reports once per binding, naming its fields); MINOR fixed: a plain field read after the
  whole record was given away is E0501, the empty `for` arm, cases for a sum `self` and
  three-field records.
- spec-reviewer (review rulings, a323e7c; A 7d9c4f4, B df5b52b, C a323e7c): fix-then-ship — 4
  MAJOR fixed in fcea027 and 51643c5 (a `var` resource is also judged as a `let`; `take` twice
  pinned in `check/1157`; tasks left out of E0503, recorded in FL-14; E0422 through a type
  parameter recorded in FL-5 and deferred, #77); MINOR fixed: a pattern part's fix takes its
  parameter, `check/0051` accepts a written `fn(Io) -> Io`; MINOR recorded: `take` on a
  non-resource beside #51 (FL-4); spec gaps to `ruling` #78; FL-7 closure result deferred, #79.
- rust-reviewer (review rulings, a323e7c): fix-then-ship — 2 MAJOR fixed in fcea027 (a lent
  value stored into a field is E0503, cases `put`, `replace`, `paren`, `both` in `check/1158`);
  MINOR fixed: give-aways queued in one pass (no quadratic insert), a parenthesised receiver,
  one `take_receivers` set, 1158's comments. Kept: `place_tys` for every name and field, the
  E0200 beside E0503 for a closure under `fn(take T)`.
- spec-reviewer (review #78, abb892a): fix-then-ship — 1 MAJOR fixed (an unused binding of a
  type that is E0422's keeps a `review` E0161 fix; `risky` now walks collections' arguments and
  sums' payloads); MINOR fixed: a constructor's own E0422 advice, nested `Result<Option<…>>`
  pinned in `check/0053`; recorded in FL-5: E0500 beside E0422 for a resource lent to a generic,
  an explicit type argument reported at the callee. #77 fixed by this change.
- rust-reviewer (review #78, abb892a): fix-then-ship — 1 MAJOR fixed (constructor message;
  `Task<Handle>` and a generic pass-through are E0422 as rev 295 reads, recorded in FL-5);
  MINOR pinned: one report each for a written and an inferred `Box`, a `var` of one, a tuple
  field. Kept: lowering each written generic type (linear, bounded by E0059).
