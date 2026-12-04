# 032: Closures and `Seq` in the interpreter

**Implements:** DOC-SPEC (rev 312) 5 ("Closures"), 7 (`for` over a `Seq`, `return` and `?` in a
closure, "Iteration" and its six `Seq` rules), 13 ("Sequences" listing), 15 ("Sequences",
"Interpreter"). Builds on 028 (core), 031 (std runtime), 025 (captures). **Pitfalls:** INV-3,
INV-5, INV-6, IMP-11, IMP-23, IMP-24. **Issues:** #95, #126 (records only). Interface dispatch, `is` patterns and
`find_cause` moved to #127 at design review. **Status:** built

## Scope

| In | Out (owner) |
| --- | --- |
| Lambdas: capture by value, function values passed and returned, `return` and `?` leaving only the closure, tuple-pattern parameters; closures in every std higher-order native | A lambda `mut` parameter, a `mut` argument through a function value (CL-3, #130) |
| A one-field constructor, and a std function, used as a value (`xs.map(Some)`, `xs.map(bytes.to_hex)`); a call of any callee that is not a name or member (`make(1)(2)`), or of a constant of function type | A constructor of two or more fields as a value (CL-4, ruling #131); `break`/`continue` outside a loop (CL-5, ruling #132) |
| `Seq`: every builder, adapter and consumer of DOC-SPEC 13, `seq()` on `List`, `Map`, `Set`, `for` over a `Seq` | Fusing a chain into a loop (optional, §15) |
| `Seq.min`, `max`, `to_set` through the built-in `Ord` | `Ord`, `Show`, `Add`… through a package `impl`; bound calls; `is`; `find_cause` (#127) |
| | `Show` of a `Seq` (#121); traps and limits beyond the depth and size counters (#96); left-nested `chain` cost and closure frame size (#133) |

## Design

**Closures.** `Program.lambdas: Vec<Lambda { params: Vec<Pat>, body: Expr, captures: Vec<Slot>,
slots: u32, loc }>`; `Expr::Closure(LambdaId)`. A lambda shares its enclosing body's slot
numbering, so its body lowers in place with no renaming, and its frame has the enclosing
body's size (patched when that body is done). Lowering keeps a stack of open lambdas: every
local read, place root or called local adds its slot to each open lambda's *used* set, every
binding made inside adds to each one's *bound* set; `captures = used − bound`, so a nested
lambda's captures are captured by the outer one too, and `self` is an ordinary slot.
Evaluating the closure copies those slots' values: `Callable::Closure(Rc<Closure { lambda,
captured: Vec<(Slot, Value)> }>)`. A call makes a fresh frame, writes the captures, binds each
parameter by its pattern, and runs the body; `Flow::Return` stops at the call, so `return` and
`?` leave only the closure (§7); a `break` or `continue` that leaves a body fails as not built
(CL-5). `Callable` also gains `Ctor { ty, variant }` (`Expr::CtorFunc`, one field only, CL-4)
and `Std(op)` (`Expr::StdFunc`). A `mut` parameter of a lambda, or a `mut` argument through
`CallValue`, lowers to not built (CL-3). Closure calls count in the call-depth limit, so a deep
closure chain traps `StackOverflow`; `Drop`'s worklist takes a closure's captures, so a deep
chain drops without recursion.

**`Seq`** (§15). `Value::Seq(Rc<SeqNode>)`; the node is never changed after it is built.
`SeqNode` is `Empty | Range | CountFrom | Repeat | Unfold | Items(Value)` (a `List` or `Set`,
or a `Map` read as `(k, v)` tuples) `| Map | Filter | FilterMap | FlatMap | Limit | Skip |
KeepWhile | SkipWhile | Chain | Zip | Enumerate | Chunks | Resume(Box<Cursor>)`. A traversal
builds a `Cursor` tree mirroring the node and pulls with `Interp::next(&mut Cursor) ->
Eval<Option<Value>>`. Adapters are natives that only build a node: nothing runs until a
consumer or a `for` pulls (rule 2). Each traversal starts from the node, so a `Seq` traversed
twice yields the same items (rule 4), and `seq()` holds the collection value, so a later change
to the variable is not seen. Pull discipline is SE-1. `split_first` returns the first item and
`Resume(cursor)`, a snapshot of the cursor; traversing it clones the snapshot. The snapshot
holds traversal state (an `unfold` state, a `flat_map`'s inner cursor), never a cache of items
already given, so each traversal still computes every item afresh (IMP-24). `for` over a
`Seq` pulls one item per pass, so `for x in Seq.count_from(0) { … break }` ends. Building a
cursor and each pull count in the evaluator's depth counter (`Interp::enter`/`leave`), so a
100,000-adapter chain fails cleanly rather than exhausting the host stack. `Drop`'s worklist
covers `Seq` nodes and the cursors inside a `Resume`, walked with a stack. `to_list`, `to_set`
and a chunk stop at the std runtime's size limit, so `Seq.repeat(0).to_list()` ends the test,
not the process. The natives live in `natives/seq.rs`, so the one-source test covers `Seq`
with no exemption.

## Errors and recovery

No new diagnostic codes. Lowering stays total; every construct still out of scope is a
not-built node naming its issue, and no `#95` cite is left. Running never panics: a broken
lowering invariant is an internal error for the test.

## Spec gaps

- **CL-1** Captures are the locals a closure reads that are bound outside it, copied when the
  closure value is made (§5 "captures by value"). A `var` changed later is not seen.
- **CL-2** A one-field constructor and a std function are function values; a constructor with
  none is a value. Any callee that is not a name or a member, or a constant of function type, is
  called as a function value.
- **CL-3** A `mut` argument through a function value is not built (#130): §5 lets `fn(mut T)`
  be a type, and the write-back through a value is unspecified. The checker types a lambda's
  `mut` parameter as a read one (noted on #130), so that half cannot reach the interpreter.
- **CL-4** A constructor of two or more fields as a value is not built: its fields are labeled
  (DOC-SPEC 4) and a positional call could swap them. Ruling #131.
- **CL-5** `break`/`continue` outside a loop, closures included, checks clean but has no
  meaning; not built. Ruling #132.
- **SE-1** Pull order: `limit(n)` never pulls item n+1; `keep_while` never pulls past the first
  false; `zip` pulls `self` then `other`; `chain` pulls `more` only once `self` ends; `skip`
  pulls on the first pull; `chunks` one chunk per pull. DOC-SPEC 7 rule 3 says evaluation order cannot
  be observed, but a trap in a given function observes it: ruling #128.
- **SE-2** `Seq.range(from:, to:)` with `to <= from` is empty; `count_from` past `Int.max`
  traps `Overflow` when that item is pulled.
- **SE-3** `Seq.min`/`max` and `to_set` keep the first of equal items, as `List.min`/`max` do
  (SR-13).
- **SR-12** (#126) ruled by rev 312: the special floats of every width are written `math.nan`,
  `math.inf`, `-math.inf`; `Bytes` and the special `Float32` values are the forms that do not
  read back. Records only.

Found while building, outside this slice: a lambda's tuple-pattern parameter over a still
unsolved element type binds its parts as unknown, so `[(1, "a")].map(fn((n, s)) { f"{s}" })`
fails as not built (noted on #49); `Show` of a `Seq` is unsettled (noted on #121).

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `test/0010-closures` | accepts | capture by value, nested capture, `self` captured in a method, returned and composed closures, a call of a call's result, a constant of function type, closures in `map`/`filter`/`fold`/`sort_by`/`any`/`Option.map`, tuple-pattern parameters, `return` and `?` inside a closure, constructor and std function as values, a 100,000-deep closure chain dropping (CL-1, CL-2) |
| `test/0011-seq` | accepts | every builder, adapter and consumer; `for` over a `Seq` with `break` on `count_from`; bounded consumers on unbounded sources; a `Seq` traversed twice; `split_first` and its rest; a list changed after `seq()` (SE-2, SE-3) |
| `test/0012-seq-laziness` | accepts | adapters with functions that no consumer reaches; pull counts of `limit`, `keep_while`, `zip`, `chain`, `first`, `find`, `skip`, `chunks`, `split_first` (SE-1) |
| `test/1006-closure-seq-failures` | rejects | a trap inside a closure under `map`, inside an adapter at the consumer, `count_from` past the maximum, a failed `t.equal` showing a `Seq`-built list, a closure's `return` not leaving the test, a 100,000-deep closure call trapping `StackOverflow`, a `var` changed after capture (CL-1) |
| `check/1171-closure-seq-rejects` | rejects | `xs.map(None)` (E0200, CL-2); a capability captured in a `Seq` adapter closure (E0441) |
| `test/1003-not-built-yet` | rejects | loses the closure, `seq` and std-function tests; gains CL-3 (through a local and a returned function), CL-4, CL-5, a 100,000-adapter chain (#96); `.cmp`, `Ord` and `Show` through a bound now cite #127 |
| `crates/agl/tests/std_natives.rs` | both | the `#95` exemption is gone: every std member has a native |
| `agl-interp` `seq.rs` unit test | accepts | a million nested `Resume` snapshots drop without recursion |

## Review

- spec-reviewer (design): rethink. Run-time head-type dispatch is unsound (coherence does not
  make a value's head type pick the impl a monomorphized call would: refinement impls, generic
  impls over a union value). The coordinator cut the slice: dispatch, `is` and `find_cause` to
  #127 with the counterexamples; rulings #128 (SE-1) and #129 (refinement impls); CL-3 to #130.
- spec-reviewer (review, 5b29f5b): fix-then-ship. BLOCKER fixed: a multi-field constructor as a
  value no longer runs positionally (CL-4, ruling #131, pinned in 1003). MAJORs fixed: `break` in
  a closure fails as not built (CL-5, ruling #132); a constant of function type is called as a
  value (0010); rejecting cases for `map(None)` and a capability in an adapter (check/1171), CL-1
  run failure (1006). MINORs fixed: §7 cite for SE-1 (and on #128), pitfall cites, the long-chain
  case moved to 1003. Spec wording noted for DOC-SPEC 16: §10's "Plain data" row lets function
  values be stored in data and cross tasks, against §7 rule 5 and E0611.
- rust-reviewer (review, 5b29f5b): fix-then-ship. BLOCKER fixed: nested `Resume` snapshots
  dropped by recursion (cursor worklist, unit test). MAJOR fixed: `to_list`/`to_set`/`chunks`
  honour the size limit. MINORs fixed: `make()(mut n)` pinned in 1003, the duplicated `mut`
  check and depth checks folded into helpers. MINORs deferred: left-nested `chain` cost and
  closure frame size (#133). The lambda `mut` parameter branch is unreachable until the checker
  types it (#130).
