# 505: An `if` join keeps a branch's literal open, and nested arguments deferred by shape

## Scope

Two join defects found while building design 459 (#519), both in `agl-check`'s join code.

- **#505 (RC-8j).** A value `if` with no expected type settles an integer literal in its first
  branch before the `else` joins it: `let x = if c { Box(v: 5, w: 0) } else { b }` with
  `b: Box<Int8>` is E0200 "expected `Int8`, found `Int`" at `5`, while
  `[Box(v: 5, w: 0), b]` is clean. Probed on `1f397b02`: the same for a bare literal
  (`if c { 5 } else { x8 }`: E0200 at `x8`), an `else if` chain, and a block-bodied `match`
  arm (`true => { Box(v: 5, w: 0) },`). A bare `match` arm is already clean.
- **#518 (RC-8k), part 2 only.** `deferred_arg` decides by spelling whether a nested argument
  holds a deferred lambda: parentheses, list and tuple literals, and calls to an upper-case bare
  name. Three shapes built at the join escape it and give E0210 at the lambda's parameter:
  another module's constructor (`box.Box(v: fn(x) { x }, w: 0)`), a generic call whose result
  holds its own parameter (`wrap(fn(x) { x })`), and an `if`/`match` (`if c { [fn(x) { x }] }
  else { [g] }`).
- **Not in this slice: #518 part 1** (defer only the lambda leaves, so a deferred argument's
  other leaves add values). It needs the argument join to settle part-way through typing one
  argument, which `drive`'s frame walk does not do: a new `deferred` issue (see below).
  `check/1304`'s `lambda_leaf_deferred_whole` keeps pinning today's behaviour.

## Design

### RC-8j: a branch's final expression does not default its literals

Cause: `leave` (`infer.rs`, after `close_scope`) calls `default_lits()` when the closing node's
parent is a `Block`, `File` or `ImplDecl` (decision T-4: a literal defaults at the end of its
statement). An `if` branch's final expression is a child of the branch `Block`, so it defaults
before the `else` is typed; a bare `match` arm's is a child of `MatchArm`, so it does not.

Design review (p01, p02, p03) showed the tail is only half of it: `default_lits` takes *all*
of `self.lits`, so any statement that ends inside a later branch, arm, lambda body or `for`
body (`if c { 5 } else { let z = 1 \n x8 }`) defaults the earlier branch's pending literal,
even with a bare arm or in a list.

Rule (T-4 read exactly, not superseded): **a literal defaults at the end of the innermost
statement that contains it; a block's final expression is not a statement.** Two changes in
`leave`/`default_lits`:

1. A closing node whose parent is a `Block` and which is that block's final expression does not
   default (it is the block's value, which flows to the enclosing expression).
2. A statement that ends (parent `Block`, `File` or `ImplDecl`, not a final expression) defaults
   only the pending literals whose node lies inside its own node range (span containment); the
   others stay pending for their own statement. A frame-depth partition is not enough: the
   earlier literal can sit deeper (`Cell(v: 5, …)`).

A function or lambda body's final literal defaults when the declaration/statement holding it
ends, or takes the expected (return) type first, as today. The literal's variable reaches the
join open, as a list element's does (`join_expect`/`open_positions` leave a literal's variable
as is). Observable widening, intended (DOC-SPEC 4 "from context"): `(if c { 5 } else { 6 }) +
x8` becomes clean at `Int8` (two E0200 today). A literal that nothing else types still defaults
at its statement's end (`let x = if c { 1 } else { 2 }` is `Int`); an out-of-range literal
stays one E0201.

### RC-8k (part): the deferral test follows the built-at-join shapes

`deferred_arg` keeps its meaning (the argument is typed after its call's joins settle, whole,
adding no value) but decides by RC-8c/RC-8h's *built at the join* test instead of spelling. It
descends into, recursively, and defers when it reaches an unannotated lambda:

1. `ParenExpr`, `ListExpr`, `TupleExpr`: every element (as today);
2. `IfExpr` / `MatchExpr` only when **every** branch's final value is itself built (a shape in
   this list) or diverges syntactically (`return`, `break`, `continue`, `todo`): then each
   branch's final value. An `if` with a name branch (`if c { [Some(fn(x) { x })] } else { os }`)
   is not built (RC-8h): not deferred, it fixes `T`, as today;
3. `CallExpr` whose callee, resolved by name before it is typed (`res`, a bare name or a module
   path, constructors and functions alike), passes the signature-level container predicate of
   `plan_call_site`: no type arguments written, each type argument of its result is one of its
   own type parameters, unbounded, held bare by every parameter that mentions it. That predicate
   is factored out of `plan_call_site` into one helper both call. A non-generic constructor
   (`Holder(f: fn(x) { x }, w: 0)`, whose field type already types `x`), a bounded parameter,
   written type arguments, or a callee that does not resolve statically (a local, a method, a
   field) is not descended: not deferred, as today.

Code: `join.rs` (`deferred_arg`, the shared predicate); `infer.rs` only for RC-8j and what the
predicate needs. Three other workers are in `agl-check`: keep the `infer.rs` footprint small.

## Errors and recovery

No new code. #505 removes a false E0200 (and its follow-on E0200 at a `return` for the
`else if` chain). #518's shapes lose a false E0210. A real mismatch keeps one diagnostic:
`if c { Box(v: 300, w: 0) } else { b }` is E0201 at `300`, as `[Box(v: 300, w: 0), b]` is.

## Spec gaps

- RC-8j: DOC-SPEC 4 says a literal's type "comes from context and defaults to `Int`"; T-4
  says "at the end of its statement". RC-8j clarifies T-4: the statement is the innermost one
  containing the literal, a block's final expression is not one, and a statement's end
  defaults only its own literals. New row, a clarification of T-4.
- RC-8k (part): new row superseding RC-8h's "a list, tuple or constructor call built around
  one" spelling, and RC-8h's limitation sentence on what deferral sees. Part 1 stays open in the new `deferred` issue; RC-8h's "deferred like any
  other" sentence stands until then.

## Changes to existing cases

- `check/1410` `none_left`: the E0200 at `return v` goes. The literal `5` now meets
  `missing`'s `Unknown` in the join and takes it, as `[5, missing]` already did; the E0199 is
  the one root cause. `check/0017`, `check/1048` (T-4) must stay as blessed.

## Conformance plan

- `check/0107-if-join-literal-in-container` (accepting, all clean): container literal in an
  `if` in either order, bare literal, `else if` chain, block-bodied `match` arm, an earlier
  `let y = 1` in the branch; a statement in a later branch / bare arm / `else if` (p01, p02,
  p11), a list holding such an `if` (p03), a nested `if` (p04), `(if c { 5 } else { 6 }) + x8`
  (p10); the #518 part-2 shapes: `box.Box` from a second module, `wrap(fn(x) { x })`, an `if`
  and a `match` of lists.
- `check/1316-if-join-literal-in-container-mismatch` (rejecting): `if`/`match` arm with
  `Cell(v: 300, w: 0)` → one E0201 at `300`; `Cell(v: "s", w: 0)` → one E0200 at `"s"`
  (RC-8c leaf); `let x = if c { 1 } else { 2 }` then used as `Int32` → E0200 (still defaults);
  an over-`Int` literal in a branch → one E0201; `spread(g, wrap(fn(x) { "s" }))` → one E0200
  at `"s"` (today at `wrap(…)`); boundary of the predicate, each not deferred: a non-generic
  constructor `same(Holder(f: fn(x) { x }, w: 0), other: 5)` → E0200 at `5`, a bounded
  generic, written type arguments, a local callee; all-deferred `spread(fn(x) { x },
  wrap(fn(y) { y }))` → E0210.

## Deferred

- #518 part 1: #523.

## Review

- spec-reviewer (design, uncommitted note): fix-then-ship — 5 MAJOR fixed in the note (RC-8j
  range-limited defaulting, RC-8k `if`/`match` and constructors through the shared predicate,
  cases added), 3 MINOR taken (comment span, p10 pinned, T-4 framing).
- spec-reviewer (review, a530e82d): fix-then-ship — 2 MAJOR (`bind_var` cascade after an
  unknown name, RC-8j loop/lambda/guard coverage) fixed in 0d5b8f72; 2 MINOR taken.
- rust-reviewer (review, a530e82d): fix-then-ship — 3 MAJOR (quadratic `else if` argument,
  two-diagnostic `bounded_call`, unpinned branches) and 3 MINOR fixed in 0d5b8f72, feedf16e.
- spec-reviewer (round 2, 472afbfe): 1 MAJOR (empty/statement branch unrecorded) fixed in the
  RC-8k row.
- rust-reviewer (round 2, 472afbfe): ship — 1 MINOR (`deferred.contains` per argument) fixed
  with a `HashSet`.
