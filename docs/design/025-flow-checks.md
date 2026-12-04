# 025: Flow checks

**Implements:** DOC-SPEC 5 (E0410, closures: E0420, E0441), 7 (E0107, E0108, E0110, E0112),
8 (second-class values: E0440, E0441), 10 (resources: E0421, E0500, E0501), 15 build step 4.
**Pitfalls:** IMP-8, IMP-12, IMP-13, IMP-22. **Picks up:** #54, #41 (CHK-2: E0112). **Status:** A built; B and C designed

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
their methods are not modelled, so every use is an unknown callee and the walk stays silent);
E0440 on a type argument inferred at a generic call other than a parameter typed by a bare type
parameter (below).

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

**E0422** (ruled in #67, spec rev 293). At a written `List`, `Map` or `Set` whose arguments hold
a resource (lowered in the scope of its item, the outer one when nested), at a `var` whose value
holds one, and at a list literal's element that holds one unless the written expected type was
reported. A collection value is reported where it is formed or written, never again. A value
that holds a second-class one is E0440's.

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

**E0500 / E0501, linearity** (IMP-12). A new `types/flow.rs` walks each function and closure
body after typing, with an explicit work stack, so it needs no depth cap; it never gives up
silently, which would accept a program unchecked (as FL-9 rules for E0107). It reads
binding types and, per call, the callee's receiver and parameter modes, which the type pass
records.

- **Owned:** a `let` or pattern binding whose type holds a resource (`holds_resource == Yes`), a
  `take` parameter and a `take self` receiver. A read parameter or `self` is **lent** (rule 1): never
  E0500, and `take x` of a lent `x` is E0501's sibling, not a move (it is a type error of the
  call, left to the mode check). `Task` follows rule 1 only: E0501, no E0500.
- **State** per owned binding is a pair of flags, *may be live* and *may be gone* (with the span
  of a take), joined over paths; `Lost` when passed to a callee whose modes are unknown (never
  reported). E0500 when a path leaves with *may be live*; E0501 at a use with *may be gone*.
- **Gone by:** `take x`; a `take self` call on `x`; `return` or a function's tail naming `x` as a
  value (`fn pass(r: take R) -> R { r }`); binding or storing it by value (`let y = x`, a field
  of a resource constructor); a `match` on it, whose arms own what they bind
  (`match r { Ok(f) => …, Err(e) => … }`). In a `take self` method, finishing each resource field
  of `self` (`self.file.close(fs)?`) finishes `self` (DOC-SPEC 10).
- `f(r, take r)`: the take is evaluated after the lend, left to right; accepted.
- **Leaving:** falling off a scope's end, `return`, and `break`/`continue` out of a loop body that
  owns a binding check it; `?`, a trap and `todo` abandon (rule 4). A loop body is walked twice,
  but only paths that reach the end of the body or `continue` feed the second pass, so a body
  that always `break`s gives no false E0501.
- `let (a, _) = two_resources()` drops a resource through `_`: E0500 at the `_` (decision N-15
  left it here).
- Cascades: an unused resource binding is E0161 only. `let _ = r` is E0331 only. A binding that
  got E0501 gets no E0500.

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
| FL-6 | Unused resource binding: E0161 or E0500 | E0161 |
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
