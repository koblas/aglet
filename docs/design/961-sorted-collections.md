# 961: `std.collections`: `SortedMap` and `SortedSet`

**Implements:** DOC-SPEC 13, "Linked structures" (the ordered map and set) and rule 7 of "Order in `Map` and `Set`"; DOC-SPEC 15, the `Map`, `Set` lowering row, for these two types. **Pitfalls:** IMP-27. **Status:** reviewed

Read at rev 877, whose text for all of these is the text of rev 862. Rev 877 also moves methods out of `impl` blocks; the compiler does not take that yet, so the interface file and the cases use the syntax it takes.

## Scope

Every listed member of both types, in `agl run` and `agl build`. `Map` and `Set` do not change. #962 makes them hash tables after this.

## Design

**Two hidden records over the tree**, pushed by `linked_types` as `Heap` is (design 939, part 2):

```
SortedMap<K, V> = { entries: Map<K, V> }
SortedSet<T>    = { items: Set<T> }
```

Layout, counts, drops, crossing marks, copy on write, the always-copy mode, `==` and the structural hash are those a record and today's tree have. New are the members, a `seq` source over a range of ranks, the debug arms and a codec for generation.

**The seam for #962.** `ValTy::Map`, `ValTy::Set`, `Value::Map` and `Value::Set` are the tree today. Four users of it are not the prelude's types: both sorted types, `Heap`, and the `index` of `Lru`. So that #962 can give the tree its own type, the new code names it in few places:

- Lowering: `linked_types` makes each field type with `tree_map(k, v)` or `tree_set(t)`.
- Interpreter: the bodies of the `Map` and `Set` members that search move from `coll.rs` into functions over `Ordered` that take no `Value::Map` or `Value::Set`; the prelude's members and `natives/sorted.rs` both call them.
- Build: `Module::tree_ty(t)` gives the tree type inside a `Map`, a `Set` or a sorted type, and `tree_member` works on that. `emit/sorted.rs` holds what only the sorted types have.
- `agl-rt/src/tree.rs` knows no language type, and stays.

#962 must also repoint what this slice reuses as it is: the codecs in `codec.rs` and the generation and shrinking in `forall.rs`; the `Map` and `Set` arms of `==`, the hash and the debug text (`value.rs`, `emit/helper.rs`, `emit.rs`), since the sorted types compare in order; and `Heap` and `Lru` (`emit/heap.rs`, `emit/lru.rs`, `natives/queues.rs`, `natives/lru.rs`).

| Member | Steps | Copies |
| --- | --- | --- |
| `empty`, `from` | `from`: the stable merge sort `List.sort` runs, one compare of each neighbour with the entry last kept, then a balanced tree | - |
| `len`, `is_empty` | the length. No `cmp`. `@noalloc` | never |
| `get`, `has` | the search. `@noalloc` | never |
| `first`, `last` | rank 0 and rank `len - 1`. No `cmp`. `@noalloc` | never |
| `insert` | the search, then a write or an insert at the rank | the path, where shared |
| `remove` | the search; a hit removes at the rank | the path, where shared; a miss, nothing |
| `keys`, `values`, `entries`, `to_list` | a new list, in key order | - |
| `seq` | a walk over ranks 0 to `len` | never |
| `between` | keeps the bounds; the first pull of a walk makes two searches, then walks the ranks between them | never |

**`from`** has its own runtime call, `agl_rt_sorted_from`. `Map.from` in the build inserts one entry at a time, so a `cmp` that breaks the `Ord` laws, or traps for some pairs only, can answer differently there than in `agl run`. The sorted types compare the pairs the interpreter compares, as `Heap.from` does.

**`between`** computes nothing when it is called, as DOC-SPEC 7 says of every `Seq` ("Nothing is computed until a `for` loop or a consuming method asks"). The value it gives holds the tree and the two bounds, each an owner. The first pull of a walk finds the rank of `low`, then of `high`, by the search `get` uses: `Ok(i)` and `Err(i)` both give the first entry not less than the bound, since no two keys are equal. The range is `[low, max(low, high))`, and later pulls compare nothing. Each walk searches again. A trap in either search is raised at that pull, as `count_from`'s is (SE-2), and a trap in the first skips the second. A later write to the map does not show in the walk (as for `Map.seq`). The walk reads by rank (`agl_rt_tree_nth`, O(log n) a step) and copies no list; `seq` is the same source with the whole range and no search.

The searches run after the call that made the `Seq` has returned, so the node carries the key's order: in the interpreter a new `SeqNode` has the `OrdBy`, which the pull puts in place while it searches; in the build the emitted step function is made for one order, and the key it is cached under must tell apart two orders over one lowered type (a type and its refinement are one type there). As built, no program reaches two such orders, since a second `impl Ord` for a refinement is `type-impl-duplicate`: the order in the key is a guard.

**A trap in `cmp`** leaves the map or set as it was, releases what the call took, and is raised at the call, or for `between` at the pull (TK-28, LNK-15). `insert` and `remove` search before they take the tree to change; the interpreter's `Map.insert` and `Set.insert` take it first today, and the shared body must not.

**Checker and lowering.** `SortedMap<K: Ord, V>` and `SortedSet<T: Ord>` on the types and on the `impl` of `empty` and `from`; the methods under a plain `impl`, as `Heap`'s. `args_meet_bounds` treats both as `Heap`, so a resource key gives one report. `ORDERS` gets `from`, `get`, `has`, `insert`, `remove` and `between` of `SortedMap`, and those but `get` of `SortedSet`. `std_op_at` gives `empty` and `from` their type arguments. `reach.rs` treats the key as `Map`'s. `STD_NO_CODEC` gets both. `noalloc.rs` judges `get` and `has` by the key's `cmp`, as `Map.get` (NA-17). `COLLECTIONS` in `capture.rs` as for `Heap`.

**Generation.** `codec.rs` gives each the codec of its hidden record, with the type arguments of the type: one field, whose codec is `Map`'s or `Set`'s. So `t.forall`, laws and contract tests make and shrink both with no new arm. No JSON reaches that codec, since the checker refuses it.

## Errors and recovery

No new code. A key with no `Ord` is `type-bound-not-satisfied` at the written type. A written type and a bounded call are two sites, so `let m: collections.SortedMap<Color, Int> = collections.SortedMap.empty()` has two reports (SB-3), as `Heap` has today.

## Spec gaps

| Id | Question | Choice |
| --- | --- | --- |
| LNK-27 | The signatures of `SortedSet`, which the listing only names | `Set`'s, for the members `Set` has: `SortedSet.from(items: List<T>)`, `has(self, item: T) -> Bool`, `insert(mut self, item: T)`, `remove(mut self, item: T)`, `to_list(self) -> List<T>`, `seq(self) -> Seq<T>`, `len`, `is_empty`. The rest follow `SortedMap`: `first` and `last` give `Option<T>`, `between(self; low: T, high: T) -> Seq<T>` |
| LNK-28 | JSON, `Ord` and `Show` | None. DOC-SPEC 6 leaves every opaque type but `Instant` and `Duration` without a JSON codec (as LNK-6). `entries()` and `to_list()` have one, and `from` reads it back |
| LNK-29 | Generated values | Made and shrunk as `Map`'s and `Set`'s are: `Data` grants them |
| LNK-30 | `between` with `low` greater than `high`, or equal to it | Empty, with no trap: no key is at least `low` and below `high`. `Seq.range` does the same |
| LNK-31 | When `between` compares, and what a later write does | At the first pull of each walk, `low` first (DOC-SPEC 7: nothing is computed until a consumer asks), so a trap in `cmp` is raised there, as SE-2. The walk is over the value as it was at the call |
| LNK-32 | Which key stays when an equal one comes | The stored one, or in `from` the first in the list; the later value wins (SR-13). Visible with `-0.0` and `0.0`, and with a package `cmp` that ties |
| LNK-33 | When two are equal | When they hold equal entries, by `==`, in the same order, however they were built. Keys that tie under `cmp` and differ under `==` make them unequal |
| LNK-34 | What `string.debug` prints (SR-12) | `SortedMap.from([(k, v), …])` and `SortedSet.from([a, …])`, in order: an expression that builds an equal value, under the unqualified name (IN-10) |
| LNK-35 | Members and forms the listing lacks | `union`, `intersect` and `minus` are not added. `for x in m` is refused, since DOC-SPEC 7 names what a `for` walks; `for x in m.seq()` is the form |
| LNK-36 | Which reads are `@noalloc` | `len`, `is_empty`, `get`, `has`, `first`, `last`, as for `Heap` and `Lru`. `get` and `has` are judged by the key's `cmp` (NA-17), and any that builds an `Option` of a recursive sum is a site (NA-16, NA-18) |
| LNK-37 | Amends LNK-24: which types are still unknown names | None of the listing's |
| LNK-38 | The shape of the tree. DOC-SPEC 15 wants nodes "wide enough that a node fills a cache line or more" | **Departure.** One entry a node, the AVL tree of BK-14. No program sees the shape; it costs speed. Another shape changes `agl-rt/src/tree.rs` alone (#968) |

None needs the user. LNK-28 is reversible: adding a codec only accepts more programs.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `run/0099-sorted-map-members` | accepts | every member, on hits and misses; the issue's example; `first` and `last` on no entry, one and many; pairs whose value is an `Option`; `empty` and `from` as function values; a module-level constant; a long run of mixed calls against a plain list |
| `run/0100-sorted-set-members` | accepts | the same for `SortedSet` (LNK-27) |
| `run/0101-sorted-between` | accepts | LNK-30, LNK-31: no entry, one entry, bounds on a key, between keys, below the first, above the last, equal and reversed; walked twice; a write after the call and while it is walked; a walk left early; adapters over it |
| `run/0102-sorted-keys` | accepts | strings, floats with NaN and both zeros, `time.Duration`, a package type in its own (reversed) order; keys that tie (LNK-32); a `cmp` that breaks the `Ord` laws, alike in both; `K: Ord` generic code |
| `run/0103-sorted-data` | accepts | LNK-33, LNK-34; nested in records, lists and each other; a `SortedMap` as the key of an `Lru` |
| `run/0104-sorted-copies` | accepts | a change to a copy leaves the original, for each member that writes |
| `run/0105-sorted-cross-tasks` | accepts | a message, a capture, `Locked` contents changed in place |
| `run/0106-sorted-unions` | accepts | `SortedMap<Int, Int> \| SortedMap<String, Int>` told apart by `is`, made by `empty` and by `from` |
| `agl-run/0233-build-sorted-counts` | accepts | counted keys and values: every member, shared writes, a `between` left early, values dropped full; nothing live at the end |
| `agl-run/0234-build-sorted-copies-stats` | accepts | `build-stats`: a write to a shared map of many entries copies the path and no more; reads, `between`, `seq` and a missed `remove` copy nothing |
| `agl-run/0241-build-sorted-cmp-trap` | accepts | a trap in `insert`, `remove`, `get`, `from` (as a function value too), and the first and second search of `between`, each at the first pull and not at the call, in `isolate`, with counted keys; the map in the `Locked` cell is as it was |
| `agl-run/0205-build-storage-crosses-every-way` | accepts | a `sorted` route, with `between` |
| `agl-run/1145-build-sorted-contract-report` | rejects at run time | LNK-34's text in a contract report |
| `agl-run/1146-build-sorted-argument-never` | rejects at run time | an argument that never returns, to `insert` after a counted key and to `between` |
| `agl-run/1147-build-sorted-cmp-trap-uncaught` | rejects at run time | the report and frames of a trap in the walk of a `between` |
| `agl-run/0242-build-sorted-between-orders` | accepts | a `between` searches by the order of its own keys inside another ordered operation |
| `agl-run/0243-build-seq-trap-live`, `agl-run/0244-build-seq-split-ended` | accepts | old leaks in the build, fixed here: a trap in a pull or in a member's function, and `split_first` on an ended `Seq`, leave nothing live |
| `test/0101-sorted-generated` | accepts | LNK-29: `t.forall` and a contract test over both; sorted, no equal keys, equal to the same value made by `from`; a package key order |
| `test/1078-sorted-shrunk` | rejects | a failing property over each is shrunk and printed |
| `check/0169-sorted` | accepts | types in fields, a recursive type, the `@noalloc` reads, a marked package `cmp`, inference, a `K: Ord` bound met, a function as value, a `@notrap` body that holds and compares them |
| `check/1599-sorted-rejected-uses` | rejects | a key of a sum with no `Ord` (one report), a function, a tuple, a `Bool`, an `Option` and an unbounded `K` as key; a resource as key (one report) and as value; a key and a value of another type; `==` with functions as values; `json.encode` and `json.decode`; `<`; interpolation; `for x in m`; `union`; positional `between`; a change through a `let`; a constructor and a field |
| `check/1603-sorted-noalloc` | rejects | `insert`, `remove`, `from`, `keys`, `seq` and `between` in `@noalloc`; `get` and `has` with a package `cmp` not marked; `first`, `last` and `get` that build an `Option` of a recursive sum, directly and through a marked generic (LNK-36) |
| `check/1604-sorted-notrap` | rejects | each member called in a `@notrap` body (NT-2) |
| `api/0046-sorted-dispatch` | accepts | both reach the key's `cmp`, and no other `Ord` |
| `check/1561-slots-rejected-uses` | rejects | no longer names the two (LNK-37) |

Unit tests. `agl-rt`: `agl_rt_sorted_from` compares the pairs the interpreter's `from` compares, over the same lists as the `Heap` test; the tree it gives is balanced, with ties; the two ranks of `between` against a plain model; a trapping compare in each search, the first of which skips the second. `agl-interp`: the same list of pairs, and the cursor started at each rank over several chunks.

`sanitize.sh`: the `sorted` route in each list of routes and thread controls that has `heaped` or `cached`.

Docs: `docs/by-example/linked-structures.md`, `docs/toolchain/build.md`, `docs/llms.txt`. They say when to choose each: a sorted type where the order matters, and for a large map that several holders pass around and change; else `Map` or `Set`. They say the order of `Map` and `Set` is not promised, not that it is gone.

## Changed next to the slice

- In the build, a left operand that never returns now ends a binary expression (`binary()` in `emit.rs`), so `agl-run/1146` and `test/1015-past-instances-per-package` compile. A bare constructor as the left operand (`agl-run/0239`) and a right operand that never returns are still refused.

## Seen next to the slice

- DOC-SPEC 10's row on copying the shared nodes of a tree names `Map` and `Set`; after #962 it is the sorted types' row.
- `Map.from`, `Set.from` and `Seq.to_set` in the build compare other pairs than `agl run` does, so a `cmp` that traps or breaks the `Ord` laws can give another result. Filed as #969; #962 is expected to remove it.

## Review

- spec-reviewer (design, 3b111e3e): fix-then-ship. 4 MAJOR and 3 MINOR taken: `between` searches at the first pull and not at the call, no tuple keys, the node shape recorded as LNK-38, cases for `first` and `last` of a recursive sum, the places #962 must repoint, the search before the write, and the accepting `@notrap` body.
- spec-reviewer (review, 5ad8aaea): ship. 3 MINOR taken: a case that tells the two searches of `between` apart, the members missing from `check/1599` and `check/1603`, and this note's records of what changed next to the slice.
- rust-reviewer (review, 5ad8aaea): fix-then-ship. 1 MAJOR fixed: `split_first` on an ended `Seq` leaked in the build (older than the slice), pinned by `agl-run/0244`.
