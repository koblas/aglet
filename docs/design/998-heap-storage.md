# 998: Faster storage for `collections.Heap`

**Implements:** DOC-SPEC 13 (Linked structures), 15 (nodes that fill a cache line). **Decisions kept:** LNK-12 to LNK-15, LNK-36, LNK-39, BK-103, BK-116. **Decision made:** BK-157. **Status:** built

## Scope

In built programs a `Heap` becomes a sorted B-tree instead of an AVL tree with one item a node. The trial runs `dijkstra` in 27% less time. No program sees the shape, `agl run` is unchanged, and no recorded decision changes in meaning. `SortedMap`, `SortedSet` and the index of `Lru` keep `tree.rs`.

**Not chosen: an array heap with push numbers.** It is no faster on `dijkstra`, and:

- `pop`, `seq`, `==`, hash and `string.debug` would call `cmp`, so each could trap or run package code. Today the checker accepts `==` of two heaps in a `@notrap` and in a `@noalloc` function even when the item's `cmp` can trap; both answers would become wrong. (`pop` is allowed in neither.)
- None of those is given the order today: `pop` is emitted with a null `cmp`, and the trial crashed on it until the array kept the one from `push`.
- A change to a shared heap copies all of it: 62 µs at 100,000 integers, against 0.35 µs.

## Layout

New module `agl-rt/src/heap.rs`. The header stays `{ count, root, len }`; an empty heap has a null root. Every node starts with 16 bytes: `{ i64 count, u16 start, u16 len, u16 cap, u16 level }`. The entries in use are `start ..< start + len`.

| Node | Holds | Capacity |
| --- | --- | --- |
| Leaf, level 0 | Items in the order they leave | What fits in 512 bytes, 8 to 255: 31 items of 16 bytes |
| Inner | Children, then one separator for each | What fits in 512 bytes, 8 to 255: 20 for 16-byte items (the trial's least was 16) |

- **512 bytes** is the largest block the pool serves (BK-123). 256 was 4% slower on `dijkstra`; 1,024 was 3% faster but takes every node from `malloc`.
- **A lone leaf starts small**, at 64 bytes or one item, and doubles up to the full size.
- **Large items** stay inline. Past 62 bytes the minimum of 8 makes a leaf larger than 512 bytes, so it comes from `malloc`.
- **A separator is a copy of the bits of the first item below its child, with no owner of its own.** Only the front is ever removed, and the first child's separator is never read. Any other child keeps that item until all children before it are gone. This holds under an unlawful `cmp` too. Drops, copies and marking (GT-7) skip separators.
- **Full means all of its room in use**, `len == cap`. A node that pops have moved along (`start > 0`) takes a new entry by sliding those before it, or all when the end is reached, into the gap at the front. A node split when it merely reached its end could be nearly empty, and the bound on levels below would fail.
- **Filling.** A full node splits in half; an entry for the very end starts a new node, so rising pushes and `from` leave full leaves.
- **Emptying.** Nothing merges: an empty front node is freed, and a root with one child gives way to it. Nodes off the front and the back edge stay at least half full, so a root that splits has at least six such children, and 24 levels are more than memory can hold. The cursor of `seq` relies on that.
- **Items of no size** would divide by zero: a leaf then has room for 255. No AGL type has size zero today, not even `()`.

## Operations

| Operation | Cost for n items | When `cmp` traps |
| --- | --- | --- |
| `push` | About log2 n compares, each `cmp(stored, key)`; moves up to half a leaf | The search ends before anything is written, so nothing changes; the new item is released (LNK-15) |
| `pop` | Down the front edge; the leaf's `start` moves on | Calls no `cmp` |
| `peek`, `len` | Down the front edge; one load | Calls no `cmp` |
| `from` | The same merge as today, then full leaves | Makes nothing |
| `seq` | One allocation a walk, no copies; each step goes down from the root | Calls no `cmp` |
| `==`, hash, `string.debug` | One walk of the leaves | Calls no `cmp` of the order |

- **Equal items.** The search goes right on a tie, so a later equal lands after the earlier ones. No push number is needed.
- **`seq`** cannot follow links between leaves, since a copied path would break them. The cursor holds the heap and a position of 24 bytes, one a level.
- **Shared heaps.** `push` and `pop` copy the nodes on one path, as today: each has up to 31 items to retain. An empty `pop` returns before it copies anything (`agl-run/0206`). Two workers can each copy a node they share, and then the one that lets go last releases what it holds: the items in use or the children, never the separators.
- **A shared child under a unique root.** When `pop` replaces a one-child root by its child, that child may be shared and have one child itself. It must be made writable before it is replaced in turn. The trial missed this at first and freed a node a copy still used.

## What changes in the compiler

A `Heap` and a `SortedSet` share `ValTy::TreeSet` today, and drop, `==` and hash helpers are chosen by that type. So `Heap` needs `ValTy::Heap(item)`:

- **Matches on `TreeSet`:** `lib.rs` and `own.rs` in `agl-ir`; the field of `Heap` in `agl-check`'s `lower/mod.rs`; `emit.rs`, `helper.rs`, `json.rs`, `heap.rs`, `sorted.rs` (`tree_under`) and `seq.rs` (`over`, and the item type taken through `tree::parts`) in `agl-llvm`.
- **Node drop:** the emitted function only calls the runtime with the item's size, its release function and itself. The runtime then releases items or children, so the layout stays in one file.
- **New calls:** `agl_rt_heap_peek`, `_next`, `_list`, `_eq`, `_hash` and `_visit`. `push`, `pop`, `from` and the descriptor keep their form. A hash keeps its value.

## Choices to record

The spec leaves nothing open that a program can see, and no diagnostic changes. BK-157 records the shape, and that `allocs` and `copies` count nodes, so exact budgets change, nearly always down. LNK-38 and the "wide enough" of DOC-SPEC 15 are about the sorted types only, and stand.

BK-116 holds as written, but a push meets other stored items on its way down. Only a `cmp` that breaks the `Ord` laws, or traps for some items only, can tell.

## Conformance

There is no rejecting case, since no program is newly refused.

| Case | Pins |
| --- | --- |
| `agl-run/0393-build-heap-many-ties` | 5,000 items with few distinct keys leave as pushed; `seq` gives the same order |
| `agl-run/0394-build-heap-shared-drain` | Copies of a three-level heap of strings in one task and in two, one drained and one pushed to; nothing leaks |
| `agl-run/0395-build-heap-item-sizes` | Items that hold only `()`, of 1 byte, 64 and about 300 bytes, across several splits |
| `agl-run/0396-build-heap-deep-cmp-trap` | A trap in `cmp` at each item of a three-level heap leaves it as it was, by `==` and `seq` |
| `agl-run/0397-build-heap-stats` | Exact `allocs` and `copies` for rising pushes, random pushes, and one push to a shared heap |
| `agl-run/0398-build-heap-shapes-equal` | One set of integers by `from`, by shuffled pushes and by pops from a larger heap: equal, one hash, one text |
| `agl-run/0399-build-heap-constant` | A module constant of three levels, read by two tasks that each change a copy |
| `agl-run/0347-build-heap-lru-seq-stats` | `allocs` 930, from 1,024; `copies 0` stays |

Unit tests in `heap.rs`, with room for 8 or 20 items a node and counted items:

- Random `push`, `pop`, `from`, copies and crossings against a sorted list: order, `seq`, least fill, separators, marks, nothing left.
- The same under an unlawful `cmp`.
- The shared one-child root; the marks of a changed marked heap, and of an unmarked one over nodes still marked; two threads that each copy one shared heap.
- `==`, hash and list across shapes, the hash being the one the AVL tree gives.

`sanitize.sh` seeds `unmarked-into` and `copied-count` in `heap.rs` (its route `heaped`) and still in `tree.rs` (`cached`, `sorted`).

## As built

Apple M1 Max, `AGL_WORKERS=1`, `bench/run.py`, median of 7 alternating runs, the AVL tree of 4eebf1f0 against this:

| Benchmark | AVL tree | B-tree | Go | Peak memory, AVL / B-tree / Go |
| --- | --- | --- | --- | --- |
| `dijkstra` | 868 ms | **620 ms** | 496 ms | 351 / 337 / 97 MiB |
| `lru` | 753 ms | 748 ms | 478 ms | 2.8 / 2.8 / 4.7 MiB |
| `sort` | 123 ms | 122 ms | 417 ms | 219 / 219 / 103 MiB |
| `inventory` | 406 ms | 405 ms | 512 ms | 3.0 / 3.0 / 11.4 MiB |

`dijkstra` takes 1.25 times Go's time, from 1.75. The others hold no `Heap` and did not change.

| A heap of 100,000 integers, ns an item | AVL tree | B-tree |
| --- | --- | --- |
| `seq` in a `for` | 37.4 | 11.6 |
| `==` with an equal heap | 6.9 | 4.2 |
| A copy, drained by `pop` | 80 | 12 |

**Not measured:** x86-64 and Linux.

## Trial

Before the slice. Apple M1 Max, `AGL_WORKERS=1`, other agents' work on the machine at times. All three storages in a copy of the runtime, `cmp` called through a pointer.

**`dijkstra` as a whole**, median of 7 alternating runs; outputs equal:

| Storage | Time | Against Go | Peak memory |
| --- | --- | --- | --- |
| Go | 496 ms | 1.00 | 97 MiB |
| AVL tree, today | 865 ms | 1.74 | 351 MiB |
| **B-tree, 512 bytes** | **631 ms** | **1.27** | 337 MiB |
| B-tree, 256 / 1,024 bytes | 657 / 609 ms | 1.32 / 1.23 | 340 / 335 MiB |
| Array heap | 658 ms | 1.33 | 317 MiB |

**On GitHub** `dijkstra` takes 2.1 to 2.2 times Go's time. The same ratio would give **1.5 to 1.6**. That is a projection: nothing ran on x86-64.

**Heap alone**, ns an operation. "Hold" is one `pop` and one `push` at a steady size.

| Workload | AVL | B-tree | Array |
| --- | --- | --- | --- |
| 1 million, 16 bytes: fill / hold / drain | 604 / 832 / 98 | 213 / 276 / 16 | 18 / 250 / 193 |
| 1,000 / 10 items: hold | 202 / 71 | 100 / 48 | 97 / 41 |
| 100,000 items of 64 / 256 bytes: hold | 395 / 637 | 253 / 458 | 185 / 315 |
| 300,000 strings: fill / drain | 464 / 89 | 401 / 32 | 24 / 366 |
| Shared, 100,000 integers: push / pop | 497 / 240 | 353 / 160 | 61,900 / 63,117 |
| Bytes an item, 1 million random / rising | 64 / 64 | 26 / 18 | 50 / 50, old buffer included |

The array fills fastest by far. The B-tree was slower than today in one case only: 5%, filling with 256-byte items.

**Checked:** 60 rounds of 6,000 random operations at each of three node sizes, with ties, kept copies and strings, against the AVL tree: same order, nothing left alive.

The array was 4-ary; a binary one was not tried.

## Later: `SortedMap` and `SortedSet`

They could use the same nodes, but not this code as it is. `remove` in the middle can take the item a separator copies, so separators would need owners or repair, and nodes would have to merge. `get`, `between` and `seq` by rank would need the size of each subtree in the inner nodes.

## Review

- spec-reviewer (design, 36acd390): fix-then-ship; 4 MAJOR, 2 MINOR fixed
- spec-reviewer (review, ef8d3292): ship
- rust-reviewer (review, ef8d3292): ship; 3 MINOR fixed
