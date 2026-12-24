# 939: `std.collections`: `Slots`, `Id`, `Deque`, `Heap` and `Lru`

**Implements:** DOC-SPEC 13, module table and "Linked structures" (rev 858; part 3 rev 862); D-86. **Pitfalls:** IMP-23 (`Data` decided by structure). **Status:** part 1 (`Slots`, `Id`) built in #950; part 2 (`Deque`, `Heap`) built in #954; part 3 (`Lru`) built, below

## Scope

Part 1: the module, `Slots<T>`, `Id<T>` and all nine members, in `agl run` and `agl build`. Part of #939.
Each later part is its own PR after the last merges: `Deque` and `Heap` (part 2, its section below), `Lru` (part 3). `collections.agli` lists only what is built, so the rest are unknown names until then.

## Design

**One hidden record, no new value kind.** Lowering pushes two std types that have a body in the IR and none in the language. They have no constructor, no field a program can name, and no codec:

```
Id<T>    = { slot: Int, generation: Int }
Slots<T> = { entries: List<(Int, Int, Int, Option<T>)>, first: Int, last: Int, free: Int, len: Int }
```

An entry is `(generation, prev, next, item)`. `first`/`last`/`prev`/`next` chain the live entries in insertion order; `free` heads the chain of free entries, linked by `next`; `-1` ends a chain. A free entry has `prev == -2` and `item == None`.

- `lower/mod.rs` `std_types`: push both, with `field_tys` over `ValTy::Param(0)`, into `ids.std` and `prog.std_types`, and not into `ids.std_ctors`. `valty.rs` then gives `ValTy::Named { ty, args }` with no new arm.
- `lower/mod.rs` `field_tys`: the loop over `ids.std` asks `std_ctor` for a type's fields and gets nothing for these two; it must leave theirs alone.
- Type arguments: `Id<Node> | Id<Edge>` is a legal union, so each value records its arguments, as a package generic's does (DI-1). `mono.rs` `member_key` interns a std type's arguments; `StdRef` carries them for `Slots.empty`, the only member that makes a table from nothing; `insert` and `seq` give an `Id` those of its table. In the backend `Pat::Is` picks the member by type *and* arguments. It ignores the arguments today, for package types too (`Box<Int> | Box<String>` traps `no match arm matched`); fixed here, as `Id` needs it. Where a refinement and its base make two members alike in the backend (`Box<Pct> | Box<Int>`), it refuses the pattern, and refuses to put a value in such a union (LNK-10).
- Interpreter: both are `Value::Data`. `natives/collections.rs` holds the members. `Counted::write` on the record, then on its list, gives copy on write, and the always-copy mode copies them as it copies any record.
- Built programs: both are LLVM structs, so layout, retain, release, box, crossing marks and `==` are the ones every record has. The only counted buffer is the entries list, which `list.rs` owns: `agl_rt_list_unique` and `agl_rt_list_reserve` do the copy and the growth. `agl-rt/src/slots.rs` does the chain surgery on a `*mut` record with a type-erased entry size; `agl-llvm/src/emit/slots.rs` writes and reads the `Option<T>` in the entry, whose offset it knows. Entries are dropped by the list's own drop.

**Operations.** All are O(1), but for growth (amortised) and the one copy of the table, O(slots), when a shared value is first changed.

| Member | Steps |
| --- | --- |
| lookup (all by-id members) | in range, `prev != -2`, generation equal; else dead |
| `insert` | take the `free` head if any, else append an entry with generation 0; link at `last` |
| `replace` | look up first; a dead id changes nothing and does not copy the table (a shared box on the path to the table is copied, as for `List` and `Map`), and the item passed is released; a live one keeps its id and its place in the order |
| `remove` | look up first, as above; unlink, move the item out, add 1 to the generation, push on `free` (last freed is first reused) |
| `seq` | a source that owns the value and walks `next` from `first`; nothing is copied up front |

`get` hands out a retained item. The `prev != -2` test is needed as well as the generation: in two copies that went apart, one can hold an id whose number and generation match a slot that is free in the other.

**Generation runs out.** A generation is an `Int`. A slot whose generation is the largest `Int` when its item is removed is retired: marked free, never put on the `free` chain, so its ids stay dead and no id is ever given twice. No program reaches it (2^63 removals), so a unit test in each crate starts from a record built at the limit.

**Copies.** A copy holds the same table, so ids from before it work in it. A change to either copies the table first.

**Printing.** The record arms of `write_debug` (`value.rs`) and `printed` (`emit.rs`) would show `entries` and `free`. Both get an arm for `Slots`, found by its type id, that prints LNK-3's text; contract reports go through the same two functions. `Id` prints as the record it is. `==` is the record's own in both.

**Capabilities of the types.**

| | `Slots<T>` | `Id<T>` |
| --- | --- | --- |
| `Data` (`==`, `string.debug`, crossing tasks, `Locked` contents) | when `T` is | always, whatever `T` is |
| `Json` | no: opaque (DOC-SPEC 6) | no |
| Generated by `t.forall` and contract tests | should be, not built (LNK-6) | the same |
| `Ord`, `Show` | no: the listing gives none | no |

`Env::holds` gets one arm: `Id` holds nothing, for every leaf but `NotJson` (it has no codec) and `Discard` (std types answer as before). `STD_NO_CODEC` gets both types.
`get`, `has`, `len` and `is_empty` never allocate and are marked `@noalloc` (DOC-SPEC 10); the rest are not.

**Part 3.** `Lru` needs a structural hash over `Data` keys, which neither back end had; that is why it is last. Its section is below.

## Errors and recovery

No new code. Existing ones apply unchanged: `type-value-mismatch` for an `Id` of another type, `resource-storage-forbidden`, `capability-storage-forbidden`, `type-json-not-satisfied`, `type-bound-not-satisfied` (`Ord`, `Show`), `contract-allocation-forbidden`. `import-module-unknown` lists the new module. No member traps, but for the heap limit.

## Spec gaps

| Id | Question | Choice |
| --- | --- | --- |
| LNK-1 | Is `Id<T>` `Data` when `T` is not? | Yes: the listing says "Data" with no condition, and an id holds no `T`. IMP-23's "a generic type has it when its arguments do" is read as a rule about what a value holds |
| LNK-2 | When are two `Slots` equal? | When no operation can tell them apart: the same ids, items and order, and the same free slots in the same order. Equal contents with another history are not equal, since the next `insert` would give different ids. Equal arguments then give equal results, as for every other `Data` type |
| LNK-3 | What does `string.debug` print? | `Id(slot: 0, generation: 0)`, and `Slots(items: [(Id(…), item), …], free: [Id(…), …])`: the items in order, then the ids the next inserts give, so that two values that print alike are equal (a retired slot aside). DOC-SPEC 13 wants "an expression that builds it" for a value with no literal; none exists for an id. Default until ruled (#949) |
| LNK-4 | Which slot is reused, and what does an exhausted one do? | The last freed first; an exhausted one is retired |
| LNK-5 | Does `replace` move the item in the order of `seq`? | No: the id stays, and so does its place |
| LNK-6 | JSON and generation | No codec: opaque std types, as `rand.Seeded` (RN-8), and a decoded id would be a forged one. Generation is owed (DOC-SPEC 12, TS-22) but not built, as for `rand.Seeded`: `agl test` says so. Deferred (#948), not a language choice |
| LNK-7 | May an `Id` be a `Map` key or a `Set` item? | No: it has no `Ord` in the listing. A graph walk's visited set wants it; a candidate for DOC-SPEC 16 |
| LNK-8 | Where the module is not built whole | The three types still to come are unknown names, not "not built" refusals |

| LNK-9 | The spec's `path` example writes `Slots` and `Id` unqualified, with no import form that allows it | A program writes `collections.Slots`; `Slots` alone is `name-type-unknown` |

## Conformance plan

`run` cases run in the interpreter, the always-copy interpreter and the build with the same output; `agl-run` ones must end with nothing live.

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `run/0069-slots-members` | accepts | every member; a dead id in each by-id member; reuse with a new generation; `seq` order after reuse and `replace`; LNK-4, LNK-5 |
| `run/0071-slots-tree-path` | accepts | the spec's `path` example |
| `run/0072-slots-copies` | accepts | ids across copies; a change to a copy leaves the original; diverged copies; a write while `seq` is walked; ids out of range in an empty table and in an unrelated one (rule 3) |
| `run/0073-slots-data` | accepts | LNK-1, LNK-2, LNK-3: `==` and `string.debug`, `Id<T>` in unbounded generic code |
| `run/0074-slots-cross-tasks` | accepts | a message, a capture, and `Locked` contents changed in place |
| `agl-run/0201-build-slots-counts` | accepts | strings, lists, recursive items: `replace`/`remove` on live and dead ids, a shared write, a dropped partly walked `seq`, a table dropped full |
| `run/0076-slots-id-unions` | accepts | `Id<Node> \| Id<Edge>` and `Box<Int> \| Box<String>` told apart by `is` |
| `agl-run/1134-build-slots-contract-report` | rejects at run time | LNK-3's text in a contract report, both back ends |
| `test/1071-slots-not-generated` | rejects | LNK-6: the "not built yet" report |
| `check/0165-slots` | accepts | types in fields, a recursive node, `@noalloc` reads, inference |
| `check/1560-slots-id-of-another-type` | rejects | an `Id<Edge>` for an `Id<Node>`, in `get`, `replace` and a field |
| `check/1561-slots-rejected-uses` | rejects | `Slots` of a resource and of a capability; `==` on a `Slots` of functions; `json.encode`; `Set<Id<…>>`; interpolation; `insert` in `@noalloc`; a constructor or a field of `Id`; `Sender` in a `Locked` table, `Receiver` in a sent one; `collections.Heap` (LNK-8); a bare `Slots` (LNK-9) |
| `check/1010-unknown-module` | rejects | the message lists the module (changed) |

Unit tests: `agl-rt/src/slots.rs` and `agl-interp/src/natives/collections.rs`: chain surgery at both ends and the middle, and the retired slot.

Docs: `docs/by-example/linked-structures.md`, `docs/language/modules.md`, `docs/toolchain/build.md`.

## Part 2: `Deque` and `Heap`

Every member of both, in `agl run` and `agl build`. `Lru` stays an unknown name.

**Two more hidden records**, pushed by `linked_types` beside the first two:

```
Deque<T> = { ring: List<Option<T>>, head: Int, len: Int }
Heap<T>  = { items: Set<T> }      // a tree that holds equal items too
```

Layout, counts, drop, crossing marks, copy on write and the always-copy mode are the ones records, lists and sets have. New are the members, one `==` arm, the debug arms and one `seq` source.

**`Deque`.** `ring.len()` is the capacity. Item `i` is at `head + i`, less the capacity when past its end; each other cell is `None`, so the list's own drop and `retain` are right.

| Member | Steps | Cost |
| --- | --- | --- |
| `push_front`, `push_back` | make room, write the cell before `head` or after the last | O(1) amortised |
| `pop_front`, `pop_back` | empty: `None`, and nothing is copied; else own the ring, move the cell out, store `None` | O(1) |
| `first`, `last`, `len`, `is_empty` | read | O(1), `@noalloc` |
| `from` | a ring of the list's length | O(n) |
| `seq` | owns the value, reads one cell a step from `head` | O(1) a step |

"Own" and "make room" are one step, `rebuild`: a ring that is shared, or full at a push, is replaced by a new one with the items in order from cell 0 and `None` after them. It copies (retains) the items of a shared ring once, and moves those of a ring with one owner. New capacity, as `agl_rt_list_reserve` gives: for a push that needs more than the length holds, twice the length and at least 4; for a pop on a shared ring, the length. A shared ring that is not full is rebuilt by a push too, and must have a free cell after it. So a copy costs O(items), not O(capacity), and a steady queue never grows. In `agl-rt/src/deque.rs` it is type-erased; the emitted code passes a pointer to a `None` to fill cells with, since `agl-rt` knows no `Option` layout. A new ring carries the old one's mark (GT-7), and a stored item is marked into its ring as `put_item` does.

`==` keeps the record's test of the type arguments (`same_args`: an empty `Deque<Int>` is not an empty `Deque<String>` in a union), then compares the lengths, then the items front to back, so `head` and capacity never show. In the build `eq_body` gets an arm for it before the record arm. In the interpreter `value::equal` has no `Program`; it takes the `Deque`'s type id, which `Interp` looks up once when it is made (a `std_type` lookup compares strings). It is never recognised by shape.

**`Heap`.** `agl-rt/src/tree.rs` and `ordered.rs` already insert and remove by rank, so equal items need only another search.

| Member | Steps | Cost in the build |
| --- | --- | --- |
| `push` | `upper`: the search's bisection by rank, `cmp(stored, item)`, `Less` or `Equal` going right; insert at that rank | O(log n) |
| `pop` | remove rank 0; empty: `None`, and nothing is copied. No `cmp` | O(log n) |
| `peek`, `len`, `is_empty` | rank 0, and the length. No `cmp` | O(log n), O(1); `@noalloc` |
| `from` | the stable merge sort `List.sort` runs, then `from_sorted`; no compare of neighbours | O(n log n) |

`upper` cannot be `search` plus one: `search` stops at any equal item. In `agl run` a change costs what a `Map`'s does (design 377). Both back ends compare the same pairs in the same order in `from`, so a `cmp` that traps or breaks the `Ord` laws answers alike in both; in `push` it may not (BK-116). `agl_rt_jd_tree`'s sort is factored out and shared. `==` is the hidden `Set`'s: the items in the order they leave, by their own `==`.

**A trap in `cmp`.** `push` searches before it owns the tree: on a trap the heap is as it was and the item is released (TK-28). `from` returns an empty tree and releases what it retained, and the caller raises. `push` and `from` join `ORDERS`; the interpreter's natives go in `ORDERED`.

**Type arguments.** `empty` and `from` both make a value from nothing that records its arguments, so `std_op_at` gives `targs` for `empty` and `from` of both types. Without them `Deque<Int> | Deque<String>` could not be told apart, and `from([1])` could differ from `empty` and a push. The interpreter reads them through `std_ref`, which a std call inside a package `cmp` overwrites, so `Interp::native` restores it when a call ends: `Heap.from` runs `cmp` before it builds its value.

**Checker.** `Heap<T: Ord>` on the type and on the `impl` of `empty` and `from`; the methods sit under a plain `impl<T>`, as `Set`'s do, so a `Heap` already reported gives no second diagnostic at a call. So `Heap<fn() -> Int>` and a `Heap<T>` with no bound are `type-bound-not-satisfied` where written, as `Set` is. `args_meet_bounds` skips the bound of a resource argument for a prelude container only; it must do so for `Heap`, so `Heap<fs.File>` gives `resource-storage-forbidden` alone. `STD_NO_CODEC` gets both. A `Heap` orders its items, so `reach.rs` treats it as `Set`. The unit test over `ORDERS` in `std_sigs.rs` looks owners up among the prelude's and must learn std ones. The mutating members, `empty`, `from` and `seq` are not `@noalloc`.

| Id | Question | Choice |
| --- | --- | --- |
| LNK-11 | When are two `Deque`s equal? | When they hold equal items front to back, whatever pushes and pops made them |
| LNK-12 | When are two `Heap`s equal? | When they give equal items in the same order. Items that tie under `cmp` and differ under `==` leave in the order pushed, so two heaps that got them in other orders are not equal |
| LNK-13 | Debug text | `Deque.from([a, b])` front to back, `Heap.from([a, b])` in the order they leave: an expression that builds an equal value (SR-12), under the unqualified name (IN-10) |
| LNK-14 | Order of equal items in `Heap.from` | As in the list. Under a `cmp` that breaks the `Ord` laws, `from` and pushes of each item may order differently; `agl run` and the build still agree |
| LNK-15 | A trap in `cmp` | `push` changes nothing, as `Set.insert` (TK-28) |
| LNK-16 | JSON, `Ord`, `Show`, generation | None, as LNK-6 and LNK-7: the listing gives only `Data`. Generation is owed (#948) |
| LNK-17 | Amends LNK-8: what is still unknown | Only `Lru` |
| LNK-18 | Cost and storage of a `Deque` | O(1) at both ends, amortised for a push; popping keeps the storage, as `List` does, and a copy made by a change has room for the items, and for growth when it is a push |

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `run/0078-deque-members` | accepts | every member; both ends; empty pops; a wrapped ring, growth while wrapped; `seq`; `from([])`; an item that is itself an `Option`; a module-level constant; `empty` and `from` as function values |
| `run/0079-heap-members` | accepts | every member; items pushed in any order; five equal items among smaller and larger ones, by `push` and by `from` (LNK-14); a package `Ord`; `T: Ord` generic code; `Float` items; a `cmp` that breaks the `Ord` laws, alike in both (LNK-14) |
| `run/0086-queues-data` | accepts | LNK-11 to LNK-13: `==` and debug text of values built differently (wrapped, grown, popped), and of unequal ones; nested in records and lists |
| `run/0087-queues-copies` | accepts | a change to a copy leaves the original, at each end and for each member; a write while `seq` is walked |
| `run/0088-queues-cross-tasks` | accepts | a message, a capture, `Locked` contents changed in place |
| `run/0089-queues-unions` | accepts | `Deque<Int> \| Deque<String>` and the same for `Heap`, made by `empty` and by `from`; two empties of different item types are not equal; `Heap.from` of package types whose `cmp` calls std members |
| `agl-run/0205-build-queues-counts` | accepts | counted items: growth, wrap, shared writes, a `seq` left early, values dropped full; nothing live at the end |
| `agl-run/0206-build-queues-copies-stats` | accepts | `build-stats`: an empty pop on a shared value copies nothing; a push that grows a shared ring copies once |
| `agl-run/0207-build-heap-cmp-trap` | accepts | LNK-15: a trap in `push` and `from` in `isolate`, with counted items; the heap in the `Locked` cell is as it was |
| `agl-run/1136-build-heap-cmp-trap-uncaught` | rejects at run time | the report and frames of a trap in `push` |
| `agl-run/1137-build-queues-contract-report` | rejects at run time | LNK-13's text in a contract report |
| `agl-run/1138-build-ordered-value-cmp-trap` | rejects at run time | `Heap.from` and `Set.from` as function values, the `cmp` trapping |
| `agl-run/1139-build-queues-argument-never` | rejects at run time | an argument that never returns, to `from`, `push` and `push_back` |
| `test/0096-queues-equality` | accepts | LNK-11, LNK-12 in `t.equal`, `t.not_equal` and `List.contains` |
| `test/1072-queues-not-generated` | rejects | LNK-16: the "not built yet" report |
| `check/0166-queues` | accepts | types in fields, a recursive type, `@noalloc` reads, inference, a `T: Ord` bound met |
| `check/1562-queues-rejected-uses` | rejects | an item of another type; `Heap` of a type with no `Ord` and of an unbounded `T`; a resource inside a `Deque`, and inside a `Heap` with one diagnostic; `==` on a `Deque` of functions; `json.encode`; interpolation; a push in `@noalloc`; `Heap.seq`; a constructor and a field |
| `api/0040-heap-dispatch` | accepts | `reach.rs`: a `Heap` of a package type reaches its `cmp`, and no other `Ord` |
| `check/1561-slots-rejected-uses` | rejects | now names `Lru` (LNK-17) |

Unit tests, in both crates: 10,000 `push_back`/`pop_front` at a steady length leave the capacity as it was, from each end; a rebuild while wrapped, for each of shared or not and full or not, by a push and by a pop; `upper` over runs of equal items, tree balance and counts kept; the pairs `push` and `from` compare are the same list in both crates.

Docs: `docs/by-example/linked-structures.md`, `docs/toolchain/build.md`, `docs/llms.txt`.

## Part 3: `Lru`

Every member, in `agl run` and `agl build`. Rev 862 left `Lru` as it was, and made `Map` and `Set` hash tables over `Data` keys, with new `SortedMap` and `SortedSet`; those are other slices, and the two new types stay unknown names.

**A hash, not an order.** The listing asks only `K: Data`, so a package `Ord` is never called, even for a key that has one: its `cmp` may tie keys that `==` tells apart. A structural order would do today, but a key may hold a `Set`, and one without an order (rev 862) could be put in order only by sorting it. The `Map` slice needs the hash too.

**The rule: `a == b` gives equal hashes.** Nothing a program sees depends on a hash, so the two back ends need not agree on one, and it has no seed (LNK-25).

- Build: `Helper::Hash`, `i64 (ptr a)`, beside `Helper::Eq` and with `eq_body`'s arms: scalars mixed in; a float with NaN and zero each made one value; `String` and `Bytes` by `agl_rt_str_hash`; a list by its length and items; a `Map` or `Set` by `agl_rt_tree_hash` over its entries; a `Deque` and an `Lru` by what their `==` reads; else the tag, then the fields. What `==` refuses to build, the hash refuses with the same words. It nests as `==` does, so a deep key does to the native stack what comparing it does.
- Interpreter: `value::hash`, a worklist beside `value::equal`, with its arms. It leaves type arguments out: `same_args` takes an unknown one as equal to any.
- `Map` and `Set` are walked in key order, which today's `==` compares in. The slice that makes them hash tables must make both arms blind to order.

**One more hidden record**, pushed by `linked_types`:

```
Lru<K, V> = { entries: List<(Int, Int, Int, Int, Option<(K, V)>)>, index: Map<Int, Int>,
              first: Int, last: Int, free: Int, len: Int, capacity: Int }
```

An entry is `(hash, same, prev, next, item)`. `first`/`last`/`prev`/`next` chain the live entries from the one used longest ago to the latest; `free` heads the free ones, linked by `next`; `-1` ends a chain. `index` gives the first entry of a hash, and `same` the next one with that hash. No generation: no id leaves an `Lru`, so this is not a `Slots`. `agl-rt/src/lru.rs` keeps the links, type-erased as `slots.rs` is: `find` (hash, key and a key test in: `Helper::SameKey`, since a pair with an `Option` in it may be boxed, so the runtime cannot reach the key by an offset), `touch`, `add`, `unlink`. It drives the `index` through `tree.rs` with its own `Int` compare. `agl-llvm/src/emit/lru.rs` reads and writes the items. In the interpreter, `natives/lru.rs`.

| Member | Steps | Copies a shared value |
| --- | --- | --- |
| `sized` | empty; keeps the capacity, reserves nothing for it | - |
| `peek`, `has`, `len` | `find`; reads. `@noalloc` | never |
| `get` | `find`; a hit moves the entry to the end | on a hit that is not already the latest |
| `insert`, key present | the stored key stays, its value is replaced, the entry moves to the end; `None` | yes |
| `insert`, new key | when full, first unlink the entry at `first` and move its pair out; then `add` | yes |
| `remove` | `find`; unlink, move the value out, release the stored key | on a hit |

A new key at the full length takes the entry just freed, so `entries` never passes `capacity`. All are O(log n) in the build, for the `index`, but for the first change to a shared value, O(n). `find` runs before anything is owned; no member runs the program's code, so none can trap but at the heap limit. Arguments are evaluated before the place is walked (BK-77); one that never returns releases those held.

**`==`** asks the type arguments, as a record does, then the capacity, the length, and the entries from the one used longest ago, key and value. The record's own would see slots and the free chain. `value::equal` takes the ids of both types it knows, in one small struct that replaces its `Option<TypeId>`. **Debug text** gets an arm in `write_debug` and `printed`.

**Checker and lowering.** `Lru<K: Data, V>` on the type and on the `impl` of `sized`; the methods under a plain `impl<K, V>`, as `Heap`'s. `args_meet_bounds` treats `Lru` as `Heap`, so a resource key gives its one report where the type is written. The bound on the `impl` of `sized` reports it a second time in `let c: collections.Lru<fs.File, Int> = collections.Lru.sized(2)`, as `Heap.empty` and `Map.from` do today. Both stand: a written type and a bounded call are two sites (SB-3). `STD_NO_CODEC` gets it. `std_op_at` gives `sized` its type arguments. It joins neither `ORDERS` nor `reach.rs`. No library function is marked `@notrap` (NT-2), so a call of any member in a marked body is reported.

| Id | Question | Choice |
| --- | --- | --- |
| LNK-19 | What `insert` does with a key already there | Replaces the value, counts as a use, drops nothing and gives `None`: the result is "the entry dropped to make room". The stored key stays, as in `Map` (visible with `-0.0` and `0.0`) |
| LNK-20 | What counts as a use | `get` that finds the key, and `insert`. Not `peek` (the listing) nor `has`, which takes `self` |
| LNK-21 | When two `Lru`s are equal | When no operation can tell them apart: equal capacities, and equal entries in the same order of use (as LNK-2) |
| LNK-22 | Debug text | `Lru(capacity: 2, entries: [(k, v), …])`, the entry used longest ago first. No expression builds one, as for `Slots`; default until #949 is ruled |
| LNK-23 | JSON, `Ord`, `Show`, generation | None, as LNK-16. Generation is owed (#948) |
| LNK-24 | Amends LNK-17: what is still unknown | `Lru` is built. `SortedMap` and `SortedSet`, new in rev 862, are unknown names |
| LNK-25 | How keys are found | By a structural hash and `==`, never by a package `Ord`. The hash has no seed: no program can see it, but keys chosen to share a hash make a lookup O(n). The seed comes with hashed `Map` (rev 862) |
| LNK-26 | Members the listing lacks | `is_empty`, `seq` and a constructor from a list are not added: an unknown member is reported as on any type |

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `run/0092-lru-members` | accepts | every member; hits and misses; LNK-19, LNK-20; capacity 1; the largest capacity; refill after `remove` of the first, a middle and the last entry; `sized` as a function value; a module-level constant; a long run of mixed calls against a plain list that does the same |
| `run/0093-lru-keys` | accepts | keys found by `==`: NaN, `-0.0`, strings, tuples, sums, a `Result` whose error is a union (one passed on by `?` too), a recursive type, `Bytes` (a slice against a fresh buffer), `()`, `Float32` and the sized integers, `time.Duration`, `time.Instant`, `rand.Seeded`, `Map` and `Set` built in different orders, `Deque` wrapped or not, `Heap`, `Id`, `Slots`, an `Lru`; near misses not found; a package `Ord` that calls every key equal is not asked (LNK-25); `K: Data` generic code |
| `run/0094-lru-data` | accepts | LNK-21, LNK-22: `==` and debug text; equal by different histories; unequal by order of use, by capacity, by a value; nested in records and lists |
| `run/0095-lru-copies` | accepts | a change to a copy leaves the original, for `get`, `insert` with and without a drop, and `remove` |
| `run/0096-lru-cross-tasks` | accepts | a message, a capture, `Locked` contents changed in place |
| `run/0097-lru-unions` | accepts | `Lru<Int, Int> \| Lru<String, Int>` told apart by `is`; empty ones of different types are not equal |
| `run/0098-lru-typed-keys` | accepts | keys written as `[]`, `None` and `Err(…)`; a receiver made for the call; a constant; pairs stored behind a box |
| `agl-run/0231-build-lru-counts` | accepts | counted keys and values: every member on hits and misses, a drop, a shared write, values dropped full; nothing live at the end |
| `agl-run/0232-build-lru-copies-stats` | accepts | `build-stats`: `peek`, a missed `get` and `remove`, and a `get` of the latest entry copy nothing on a shared value |
| `agl-run/1143-build-lru-contract-report` | rejects at run time | LNK-22's text in a contract report |
| `agl-run/1144-build-lru-argument-never` | rejects at run time | an argument that never returns, to `sized` and to `insert` after a counted key |
| `test/0100-lru-equality` | accepts | LNK-21 in `t.equal`, `t.not_equal` and `List.contains` |
| `test/1077-lru-not-generated` | rejects | LNK-23: the "not built yet" report |
| `check/0168-lru` | accepts | types in fields, a recursive type, `@noalloc` on `peek`, `has` and `len`, inference, a `K: Data` bound met, a function as value, a `@notrap` body that holds one and calls nothing |
| `check/1588-lru-rejected-uses` | rejects | a key and a value of another type; a function, an unbounded `K` and a `Sender` as key; a resource as key (one report) and as value; a resource key and a function key in `let c: … = sized(…)` (two reports each, SB-3), and a function key inferred; `sized(0)`; `==` with functions as values; `json.encode`; a `Set` of them; interpolation; `get`, `insert`, `remove` and `sized` in `@noalloc`; `get` on a `let`; a constructor, a field, `is_empty` |
| `check/1589-lru-notrap` | rejects | each member called in a `@notrap` body (NT-2) |
| `check/1594-bound-fails-at-an-inner-call` | rejects | a call of a bounded `impl` with a bad argument as a receiver, inside `Some(…)`, as an argument of an unbounded generic, for a package type and as a closure's result; a written type and its call (SB-3) |
| `api/0045-lru-dispatch` | accepts | an `Lru` keyed by a type with a package `Ord` does not reach its `cmp` |
| `check/1561-slots-rejected-uses` | rejects | now names `SortedMap` and `SortedSet` (LNK-24) |

Unit tests, in both crates: keys forced to one hash, found, replaced and removed at the head, middle and end of their `same` chain, and dropped for room; the chains and the `index` against a plain model over random calls. In the interpreter, `value::hash` over pairs that `equal` calls equal, one for each arm. In `agl-llvm`, the `Hash` helper takes each type the `Eq` helper takes, and an item stored in marked storage is marked (GT-7).

Docs: `docs/by-example/linked-structures.md`, `docs/toolchain/build.md`, `docs/llms.txt`.

## Seen, not filed

- `agl build` refuses `for items in [[], [1]]`: an empty list literal inside a list literal with no written type. `agl run` takes it.
- `agl build` refuses a `let` whose value is a call with an argument of type `Never` when a later expression uses the binding as an `Int`.

## Review

- spec-reviewer (design, b06b3b00): fix-then-ship. 4 MAJOR and 3 MINOR taken: union arguments, generation recorded as not built, LNK-3 to a ruling, the missing cases. The rest of the design stood.
- spec-reviewer (review, 343ea63f): fix-then-ship. 1 MAJOR, a union of `Id<Pct>` and `Id<Int>` equal in the build, fixed.
- rust-reviewer (review, 343ea63f): fix-then-ship. 1 MAJOR, no case for an argument that never returns, fixed; 1 MINOR, this note's wording on boxes, fixed.
- spec-reviewer (design, part 2, c529531d): fix-then-ship. 4 MAJOR and 3 MINOR taken: type arguments in `Deque` equality and after a `cmp` that calls std members, one diagnostic for `Heap<fs.File>`, the `api` case, the capacity rule, the `ORDERS` test, LNK-14's wording.
- spec-reviewer (review, part 2, 14c00aa5): ship. 1 MINOR taken: `check/1562` rejects a `Heap` as a key and in text too.
- rust-reviewer (review, part 2, 14c00aa5): ship. 3 MINOR taken: an unlawful `cmp` in `run/0079`, `test/0096`, and lengths compared before the items in `value::equal`.
- spec-reviewer (design, part 3, 2600617b): fix-then-ship. 2 MAJOR and 3 MINOR taken: one report for a bad key under a written type, keys of every scalar kind in `run/0093`, two rows' wording, a key passed on by `?`, `SortedSet` in `check/1561`.
- spec-reviewer (review, part 3, 8ea92615): fix-then-ship. 2 BLOCKER, both in the rule that dropped a call's bound report under a written type (an unmet bound inside `Some(…)` or behind an opaque type had no report at all). The rule is gone and SB-3 stands as it was; `check/1594` pins the inner calls.
- rust-reviewer (review, part 3, 8ea92615): fix-then-ship. 2 MAJOR: the same rule repeated a report at every later call, gone with it; no case for `has` and `peek` with a key that never gives a value, added to `agl-run/1144`. 1 MINOR fixed: the unit tests left the index live.
