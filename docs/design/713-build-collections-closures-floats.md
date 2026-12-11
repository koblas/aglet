# 713: `agl build` compiles collections, closures and floats

**Implements:** DOC-SPEC 15 (lowering table rows `Float`, `String`/`Bytes`, `List`, `Map`/`Set`,
Sum, parameter modes, Counts; "Sequences"; "Copies"), DOC-SPEC 4 (`Float` total order, `Show`),
DOC-SPEC 10 (Copies table, rules 1 to 4), DOC-SPEC 13 (the members below). **Pitfalls:** IMP-11,
IMP-24, IMP-27, IMP-28. **Decisions:** BK-1 to BK-13, GT-16/GT-19; this slice adds BK-14 to BK-17. **Status:** built

## Scope

`agl build` compiles, and matches `agl run` byte for byte on:

- `List<T>`, `Map<K, V>`, `Set<T>` of any compiled element type, nested included, with the
  members cases `0021` to `0028` exercise (the `prelude.agli` and `list.agli` lists, less
  `par_map`, which is #711); `for` over a `List`, `Map.seq()`, `Set.seq()`, `Seq`. A member no
  case exercises stays `NotCompiled`.
- `Seq<T>`: the sources, adapters and consumers `0026` exercises.
- Closures (`Expr::Closure`, `CallValue`), and a named function used as a value.
- `Float`, `Float32`: literals, arithmetic, conversions in DOC-SPEC 4, the `Float` members, the
  `math` constants and functions, `Show`, f-strings, contract reports.
- The `String` and `Bytes` members in `prelude.agli`, and the `Option`/`Result` members.
- `args: List<String>` as a real list; `0002`, `0006-shadowing-values` and `0008` leave
  `build-skip`.

Left out: freeing and the heap limit (#714), tasks and `par_map` (#711), capabilities,
resources, `defer` (#712), simulated `Io` (#715), interval check removal (#716), fusing `Seq`
chains into loops (#719). Found in review, outside the slice: a `match` arm or `if` branch
ending in `return` is refused (#720).

## Design

**Types (`agl-ir`).** `ValTy` gains `Bytes`, `Map(K, V)`, `Set(T)`, `Seq(T)` and
`Fn(params, ret)`, filled by `agl-check/src/lower/valty.rs`. Lambda slot types are keyed by
(instance `FuncId`, `LambdaId`) in the enclosing instance's `FuncTypes`, so a lambda inside a
generic function gets one typed body per instance and the IR the interpreter reads is unchanged.
The backend emits one LLVM function per (instance, lambda).

**Counted header.** Every heap object starts with `i64 count` (ordinary, non-atomic: no tasks
yet, so the top bit stays clear). Strings keep their spec layout `{ ptr, i64 off, i64 len }`;
the buffer gains the count word but strings are never mutated in place, so no count operation
is needed on them yet.

**`List`.** `ptr` to `{ i64 count, i64 len, i64 cap, [elements] }`, elements inline at their
LLVM size and alignment. `args` is built by the runtime as a `List<String>`. Runtime calls are
type-erased: `agl_rt_list_new(cap, esize)`, `agl_rt_list_unique(slot, esize, retain_fn)`
(copies once if count > 1, calling the element type's emitted `retain` on each copied element:
nested buffers are shared, not copied), `agl_rt_list_reserve(slot, esize, n)` (grows in place
when unique, doubling). Element reads and writes are emitted GEPs. Members that take a function
(`map`, `filter`, `fold`, `find`, `any`, `all`, `sort_by`) are emitted per instance as loops;
`sort`/`sort_by` use a stable runtime merge sort with an emitted comparator.

**`Map`, `Set`: AVL tree, path-copied** (BK-14). A node is `{ i64 count, ptr left, ptr right,
i64 height, key, value }`; `Set<T>` is the same tree with a zero-sized value. The runtime owns
the tree code (`agl-rt/src/tree.rs`) behind one type-erased API, `agl_rt_tree_{get, insert,
remove, len, iter_*, from_sorted}`, taking a per-instance descriptor `{ ksize, vsize, align,
cmp_fn, retain_fn }` the backend emits. Insert and remove walk the path; each node on it is
written in place when its count is one, otherwise copied first and its children retained.
Keys compare with the emitted total-order comparator (`Ord`, floats included). Iteration is in
key order. Swapping the shape (B-tree, red-black) touches `tree.rs` only.

**Counts now, release later** (BK-15). Copy on write needs counts; freeing does not. The rule
is one sentence: **every value an expression yields to an owning position is owned; a value
that is not a new allocation is retained when it gets there.** Owning positions: a `let`/`var`
binding (patterns included), an assignment, a store into a field, collection, tree node or
closure environment, a `return` or a function's result, a `take` argument, and the value of a
block, `if` or `match` that is itself in one. So a place read (local, parameter, field,
element, capture, module `let`) is retained there, and a function or member that returns a
value it did not allocate (`or`, `fold`'s start, `find`, `get`, `first`, `last`, `Map.get`, a
`remove`/`pop` result, a capture, a module `let`) retains it before returning. Borrow
positions take no count: a read-parameter argument, the receiver of a member that only reads
during the call, an operand of `==`, `<`, an f-string or `print`. **A traversal is an owner**:
`for` over a collection and `seq()` (and every `Seq` source over a collection) retain it, so a
mutation during the traversal copies instead of changing what is traversed; the `for` loop
drops that count when the loop ends (a decrement that never frees, so the loop's extra owner
does not outlive it). Every member that builds a new buffer from existing elements (`slice`,
`filter`, `reverse`, `sort`, `concat`, `append`, `keys`, `values`, `entries`, `to_list`,
`Map.from`, `Set` algebra) retains each element it stores. Where unsure, retain: an over-count
costs a copy, an under-count shows a mutation through another owner. **No other release is
emitted.** A value that was ever shared stays over-counted, so its next mutation copies once
(then the new buffer has one owner). This departs from DOC-SPEC 10 rule 3 and the Copies row
"mutating a value that has one owner: None": a pattern that re-shares a value between
mutations (`let snap = xs` in a loop that pushes) copies every time, O(n²) where the spec
promises amortized constant time. Output is unchanged; the brief for this slice put release
and free in #714, which must restore rule 3 (recorded on #714). `agl build` output is not for
timing until then. Boxes (BK-12) and strings carry no count change: they are never mutated in
place.

**Trees under the count rule.** Every node an insert or remove writes, rotation partners
included, goes through the count check; a copied node retains its key, its value and both
children. A key or value handed out of a node is retained (a `remove` from a shared tree must
not hand out its value with count one).
**Equality and order.** The backend emits `eq` and `cmp` per type, used by `==`/`<` on
`String`, tuples, records, sums and lists, by `contains`, `sort` and tree keys, copied from
`agl-interp`'s value comparison rather than derived. `Ord` holds for `Int`, the floats,
`String`, `Bytes` and package types with an `impl Ord`: a package type's order is its `cmp`,
called as a function with a shadow-stack entry where `agl-interp` opens a frame (eval.rs, the
`cmp` call), so a trap in a key's `cmp` or a `sort_by` key reports the same trace. Equality is
structural, as the interpreter's. `Map.from` and `Set.from` keep the entry the interpreter keeps on a
duplicate key.

**Closures.** A function value is `{ ptr fn, ptr env }`. `env` is a counted box
`{ i64 count, captures… }` built when the closure is made; captured counted values are
retained. The lambda compiles to `fn(ptr env, params…) -> ret`, loading captures from `env`
into its frame slots. A named function used as a value gets a thunk with the same shape and a
null `env`. `CallValue` calls through the pointer and pushes its call site on the shadow stack
like a direct call. **The shadow stack gets an entry only where `agl-interp` opens a frame**: a
closure or function value called by a member (`List.map`, a `Seq` adapter's step) pushes the
location `agl-interp`'s `call_value` records for that call; cursor `start`/`next` thunks, tree
code and other runtime glue push nothing. So a trap's trace and the depth at which `calls` is
reached match `agl run` however long a `Seq` chain is.

**`Seq`: a tree of counted nodes, one cursor per traversal** (DOC-SPEC 15, IMP-24). A `Seq<T>`
is a function value `start: fn() -> Cursor<T>`; a `Cursor<T>` is a function value
`next: fn(ptr out) -> i1` whose `env` holds the cursor's state. A source (`range`,
`count_from`, `repeat`, `unfold`, `empty`, `List.seq`, `Map.seq`, `Set.seq`) and each adapter
are emitted per instance as a pair of thunks; an adapter's `env` holds its upstream `Seq` and
its function, so the `Seq` value is the source-and-adapter tree, never mutated. Each consumer
calls `start` once and steps the cursor. Each cursor also has a `clone` thunk;
`split_first` returns the rest as a `Seq` whose `start` clones the cursor after the first
element, as `agl-interp` resumes its cursor (natives/seq.rs), so draining a `Seq` by repeated
`split_first` is linear and never nests starts. No fusion in this slice.

**`Float`.** `double`/`float`. Arithmetic is plain IEEE (DOC-SPEC 4: floats do not trap).
`==` is `fcmp oeq a b` or (`fcmp uno a a` and `fcmp uno b b`); `<` is `fcmp olt a b` or
(`fcmp ord a a` and `fcmp uno b b`), so NaN equals NaN, sorts last, and `-0.0 == 0.0`. The
other four derive from these two (`!=` is not `==`, `a <= b` is `a < b or a == b`, `>` and
`>=` swap the operands); none is a bare `fcmp`.
`Show` calls `agl_rt_show_f64`/`agl_rt_show_f32`, a port of `agl-interp`'s `float_text` on
`core::fmt` (`{}` and `{:e}`, shortest round-trip), so output is the same bytes; contract reports
use `float_debug`'s spelling. `round`/`floor`/`trunc` return `None` for NaN, infinities and
values outside `Int`, as the interpreter does. `Float.parse` ports the interpreter's parser.
`abs`, `sqrt`, `floor`, `trunc`, `round` use LLVM intrinsics (`llvm.fabs`, `llvm.sqrt`,
`llvm.floor`, `llvm.trunc`, `llvm.round`); `min`/`max` are the interpreter's `float_pick` (natives/num.rs): a total-order
compare and `select`, so `1.0.max(nan)` is NaN and on equal values `self` is kept
(`0.0.min(-0.0)` is `0.0`); not `llvm.minnum`/`maxnum`. `pow` and the `math` functions call
the C library; the link line names `-lm` on Linux.

**`String`/`Bytes` members.** Runtime functions over `{ ptr, off, len }`. `slice`, `trim`,
`split`, `lines`, `to_bytes`, `to_string` return views of the same buffer (Copies table);
`compact`, `upper`, `lower`, `replace` and concatenation make a new buffer. Index arguments
follow the interpreter (scalar offsets for `String`, contracts as the checker states them).

## Errors and recovery

No new diagnostic. A construct still outside the backend is refused as `NotCompiled`
(BK-4, status 2), never a panic: `par_map`, tasks, capabilities other than `console`,
resources. A trap inside a closure, an adapter or a runtime member reports the trap and the
shadow-stack trace that `agl run` prints.

## Spec gaps

- **Tree shape** (DOC-SPEC 16 leaves it open): AVL with path copying, behind one runtime API
  (BK-14). Pinned by `0023`.
- **Counts before freeing** is a departure, not a gap: see BK-15 above. Recorded on #714,
  which restores rule 3. Correctness pinned by `0021`, `0023`, `0026`.
- **No `Seq` fusion yet**: DOC-SPEC 15 "Sequences" asks for it where cheap; it changes no output
  (BK-16, #719). Pinned by `0026`.

**Build order** (so a `partial` hand-off lands green): `Float` and closures (enough for
`0006`, `0008`), then `List` and copy on write (`0002`), then `String`/`Bytes`, then
`Map`/`Set`, then `Seq`.

## Conformance plan

All in `conformance/agl-run`, so each runs under `agl run` and `agl build` (BK-7).

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `0002-args-after-dashdash`, `0006-shadowing-values`, `0008-rewrites-run` | accepts | off `build-skip` |
| `0021-build-list-copy-on-write` | accepts | alias isolation after `let`, field store, capture, `mut` argument, an inner list read out with `get` then pushed, a `Map.get` value, a closure returning its capture, values passed through `or` and `fold`, an `if` result, a module `let`, a `remove` from a shared map, a `seq()` taken before a push; push growth in a loop; nested lists shared not copied; `pop`, `replace`, `remove`, `append`, `slice`, `get` |
| `0022-build-list-members` | accepts | eager members with closures, `sort`, `sort_by` (stability), `repeat`, `concat`, `unzip`, `for` |
| `0023-build-map-set-trees` | accepts | key order (a package `Ord` not in field order included), insert/replace/remove, 500 inserts and removes (rebalancing), alias isolation of a shared map (path copying), `Set` algebra, `String` and record keys |
| `0024-build-closures` | accepts | captures by value, returned closures, closures in records and lists, named function values, generic function with two closure instances |
| `0025-build-floats` | accepts | `Show` edge values, all six operators with NaN and `-0.0` on each side, `min`/`max` picks, sort with NaN, `Float32`, conversions, members, `math` |
| `0026-build-seq-pipelines` | accepts | every source, adapter and consumer; a `Seq` traversed twice; infinite source with `limit` |
| `0027-build-string-bytes-members` | accepts | every `String`/`Bytes` member, views |
| `0028-build-option-result-members` | accepts | `map`, `and_then`, `ok_or`, `map_err`, `or`, `ok` |
| `1041-build-trap-in-closure` | rejects | `Overflow` inside a closure passed to `List.map`: trace through the closure |
| `1042-build-trap-in-seq-adapter` | rejects | `Overflow` inside `fold`'s step over a `Seq` (the `map` steps do not overflow first) |
| `1047-build-trap-in-seq-map-step` | rejects | `Overflow` in a function a `Seq.map` step calls, two adapters below `to_list`: the frame is the consumer's call site |
| `1043-build-closure-call-depth` | rejects | `StackOverflow` through a function value at the `calls` limit |
| `1044-build-contract-float-list` | rejects | `requires` report showing a `Float` and a `List` argument |
| `1045-build-float-to-int-contract` | rejects | a refinement or `requires` on a value from `Float.round`'s `Some` |
| `1046-build-trap-in-key-cmp` | rejects | a package `cmp` that traps while a `Map` inserts: its frame in the trace |
| `0029-build-par-map-not-built` | refused (`build-skip`) | `par_map` stays `NotCompiled` (BK-4) |

## Seen, not filed

- `agl run` accepts `Float32(0.0)`; DOC-SPEC 4's lossless table lists only integer literals.
- `agl build` refuses the pattern `Err(E1(m))` on an error union (pattern lowering, slice 707).

## Departures in the build

- A function an adapter calls is pushed with the **consumer's** call site, passed down at run
  time, not the adapter's own location: `agl-interp` passes the consumer's `loc` into every
  step (natives/seq.rs). Pinned by `1047`. A `for` over a `Seq` with a block body uses the iterable's location, in `agl run` too
  (BK-17; `agl run` used to take the last call it had evaluated). Pinned by `1048`.
- Cursors: `start` and `next` take an `i32 site`; a cursor's clone function sits in its state
  block, not as a separate function value. `Map.seq`/`Set.seq` build the sorted entry list at
  each `start`.
- The tree descriptor `{ esize, voff, cmp, ctx, retain }` is built at each call (its `ctx`,
  the site of a package `cmp`, changes per call).
- `List` growth copies into a new doubled buffer rather than `realloc`, since nothing is freed
  and a borrow may still read the old one (BK-12, BK-15).
- A module `let` is evaluated at its first read and cached; `agl-interp` evaluates every one
  before `main`. The checker rules out a trapping module `let`, so output is the same.
  `agl_ir::Const` gained a `types` table the interpreter does not read.
- `limit`, `skip` and `chunks` clamp a negative count instead of trapping: the checker already
  proves `Natural`/`Positive` at every call.
- A contract report showing a `Seq` is still refused (`NotCompiled`); a function value prints
  `<fn>` (`1049`).
- Fix pass cases: `0030-build-retain-through-try`, `0031-build-mut-field-push`,
  `1048-build-trap-in-for-over-seq`, `1049-build-contract-fn-value`.

## Review
- spec-reviewer (design, b0c8a828): fix-then-ship — 3 BLOCKER, 5 MAJOR fixed in the note and cases before code (retain rule restated, traversal is an owner, tree nodes retain key and value, six float operators, `float_pick`, package `cmp` frames, cursor clone for `split_first`, BK-15 a departure recorded on #714); 3 MINOR fixed (BK-14..16 recorded, BK-12 stated, `0029` refusal case)
- spec-reviewer (review, 6da95429): fix-then-ship — 1 BLOCKER (retain through `?`, `ok`, `ok_or`, `map_err`), 2 MAJOR (`for` over a `Seq` frame, BK-17; `Float32` to `Float`), 1 MINOR (`<fn>` in a contract report), all fixed in 169ce0ad
- rust-reviewer (review, 6da95429): fix-then-ship — 1 BLOCKER (list size wrap), 2 MAJOR (tree invariant tests, `mut` field places), 2 MINOR (double copy on a shared push, sort leak), all fixed in 169ce0ad; one out-of-slice refusal filed as #720
- spec-reviewer (review round 2, 169ce0ad): ship
- rust-reviewer (review round 2, 169ce0ad): ship
