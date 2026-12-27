# 1015, 1016, 1019: take one out, change every one, walk them all

**Implements:** DOC-SPEC 13, 10 (Copies), 8 (purity), 5 (closures). **Invariants:** INV-3, INV-5, INV-8. **Status:** reviewed. The owner approved the spec text below, and it is in the spec at rev 934. PRs 1 (section 3) and 2 (section 1) are built. Builds on `update` (#999). No grammar change, no new diagnostic name.

## 1. `pop` (#1015)

**Name: `pop`.** Python's set has it, and `List` and `Heap` already use it here. The issue wanted the error on `pop` to point to the method; with this name the first guess is right. `popitem` is close enough that its error will offer `pop`.

- **Risk: Python's `m.pop(k)`** removes one key. The error would say only "this call does not match `pop()`", as for `rows.pop(0)` today. For `List`, `Map` and `Set` it will add "`remove` takes out the one you name", with a review fix when there is one argument.
- **Result:** `Option<T>`, and `Option<(K, V)>` for a `Map`, as `SortedMap.first` gives.
- **Sorted types: none.** `first` then `remove` copies nothing extra and costs log n, so `pop_first` would be a second way to write it (INV-8). The error for `pop` there says so.

**Why today's drains are slow.** `for` with `remove` and `break` copies the table each pass: the loop is a second owner (16,000 copies for 16,000 items). `while let Some(x) = s.seq().first()` copies nothing (`copies 0`). Its walk starts at slot 0 (`over_table` in `emit/seq.rs`), and `agl_rt_table_next` crosses every slot emptied so far: about n²/2 steps.

**Mechanism.** One new word in the table, `at`, and one rule in `hash.rs`, which both back ends compile:

1. An empty table gives `None` first, and copies nothing.
2. If fewer than 1/8 of the slots are used, the target is the smallest table at most 3/8 full; else the present size.
3. Call `writable` with that size and the current seed.
4. `at = at + 0x9E3779B97F4A7C15`, wrapping. Look at slot `at >> (64 - log2)`. When it is empty, add the constant again and look again; after as many misses as there are slots, scan. Take the entry found and close the gap as `remove` does.

**`at` belongs to the table's value.** A copy of the same shape carries it, and a rebuild sets it to 0. In `agl-rt`, `writable` copies only the slots, so it must copy `at` too; the interpreter's `clone` does so by itself. Without this, `pop` would show whether the table was shared, and `agl run` and `agl build` would differ.

Slots visited per `pop` in a model of the table (Python, real placement rule, not the runtime):

| Search | Drain, 16,384 slots | Pop and insert, 74% full | `remove` half in walk order, then drain, 16,384 slots |
| --- | --- | --- | --- |
| From slot 0 | grows with size | not run | not run |
| From where the last one stopped (Python's way) | 5 | 1,560, and grows | not run |
| Large step, then scan on (the draft) | 9 | 22 | 2,089, and grows |
| Large step, and again until one is in use (chosen) | 7 | 14 | 11 |

Python's way fails because entries pile up ahead of it. Scanning on fails when `remove` has left one long empty stretch. Without shrinking, a table left with 4 of 4,000 items costs about 1,000 slots a `pop`. `remove` is unchanged.

## 2. `update_all` (#1016)

**A method**, since a loop form changes the grammar and would be a second loop. **Name:** `update` for all items.

- **On `List` and `Map` only,** as the issue asks. `SortedMap` has `keys` and `update`, `Slots` has ids from `seq` and `update`; a changed item of a `Set`, `SortedSet` or `Heap` could belong elsewhere.
- **The body:** `fn(mut T)` for `List`, `fn(K, mut V)` for `Map`. Rust's `iter_mut` on a map gives the key too. An unused `k` is accepted; `_` is not a parameter name today.
- **The body returns `()`.** So `fn(mut n) { n + 1 }` is a type error, and a `Result` cannot be lost.
- **Early exit:** `return` ends the body for that item only. `?` on a `Result` does not check. To stop or fail, loop over indexes or `keys()` and call `update`, which copies nothing either.
- **Trap half way:** items already done keep their change, the current one keeps what the body left, the rest are untouched. As for `update`, only a `Locked` cell can show it.
- **Reading the collection in the body** gives the old value, and costs copies, since the capture is a second owner. `update`'s field-capture rule applies.
- **Copies:** none with one owner. With several, the outer buffer once, then each item's buffer at its first change. An empty collection copies nothing.
- **Not `@noalloc` or `@notrap`:** it calls a function value (NA-3).
- **A record with `ensures`, or a refined item:** judged when `update_all` returns, as for `update`.

**How.** `agl build` makes the collection unique once, then passes each item's address, as `update` does, with a preemption check per item. A `Map` is first made writable under the current seed. The marking (GT-7) reuses #999's code. `agl run` moves each item out, calls the body, and puts it back on `Ok` and `Err`.

**The error on a loop variable** (`name-binding-immutable`) gains: "`row` is a copy of an item of `rows`; to change every item, use `rows.update_all(fn(mut row) { ... })`". `infer/walks.rs` says it for a method, an assignment and a `mut` argument alike, when the type has `update_all` and the loop's body would mean the same there (`infer/loop_body.rs`, UP-14). Any other loop keeps the advice to write each item back. There is no fix.

**Still silent:** the issue's `var r = row` then `r.push(0)`. A check for "a `var` changed and never read" would catch it. That is its own issue.

## 3. `seq` on `Heap` and `Lru` (#1019)

| | `Heap` | `Lru` |
| --- | --- | --- |
| Walk | Yes, `Seq<T>` | Yes, `Seq<(K, V)>` |
| Order | The order `pop` would give, equal items as pushed. Any looser order would be a second exception to purity | From the entry used longest ago, the next to be dropped, to the latest, as `string.debug` prints. Re-inserting in this order rebuilds the same order of use |
| Cost | No copy. At most n log n steps; the tree is already ordered | No copy, n steps along the chain |
| A use? | Does not arise | No. It takes `self`, so it cannot change the order |

No `to_list`: `Deque` and `Slots` have only `seq`. `for x in h` stays an error, as for `Deque`, but `type-value-not-iterable` will say "walk `h.seq()`" for every type that has `seq`.

## Questions for the owner (answered: each default)

1. **#1019 asks for your ruling: a walk for `Heap` and for `Lru`?** Default: yes to both, in the orders above.
2. **May the one exception to purity in section 8 also cover which entry `pop` takes?** Default: yes. It is a small widening: two equal sets that walk in the same order can still pop different items.
3. **`update_all` overlaps `xs = xs.map(f)` for small items (INV-8).** Default: accept, with one line in the spec on which to use.

## Spec text (applied at rev 934)

**DOC-SPEC 13, listings.** In `Map` after `remove`, `Set` after `remove`:

```
fn pop(mut self) -> Option<(K, V)>      // takes out any one entry; None when empty
fn pop(mut self) -> Option<T>           // takes out any one item; None when empty
```

In `List` after `update`, `Map` after `update`:

```
fn update_all(mut self, body: fn(mut T) -> ())      // changes every item in place, first to last
fn update_all(mut self, body: fn(K, mut V) -> ())   // changes every value in place, in no specified order
```

In `Heap` after `is_empty`, `Lru` after `len`:

```
fn seq(self) -> Seq<T>                                     // in the order pop gives them; the heap is not changed
fn seq(self) -> Seq<(K, V)>                                // from the one used longest ago; does not count as a use
```

**DOC-SPEC 13, after "Changing an item in place":**

> **Changing every item in place.** `rows.update_all(fn(mut row) { row.push(0) })` runs the body once on each item of a `List` where it sits. For a `Map` the body takes the key and then the value, `fn(k, mut v)`, and may change the value. It returns `()`, and `return` ends it for that item only. When the body traps, the items before keep their changes, that item keeps what the body left, and the rest are unchanged. A body that names the collection sees it as it was before the call. To stop early or to fail, loop over the indexes or the keys and call `update`. To build a new list from an old one, use `map`.

**DOC-SPEC 13, "Order in `Map` and `Set`":** "Seven rules follow" becomes "Eight rules follow", and after rule 7:

> 8. `pop` takes out any one entry, and which one is no more specified than the order of a walk. It does not depend on whether the collection has another owner, and under `agl test` it follows the test's seed. While the collection has one owner, a `pop` takes constant time on average over all the changes made to it, so `while let Some(x) = s.pop() { ... }` empties a set without searching it again for each item, and its body may insert more.

**DOC-SPEC 13, "Sequences" listing:** the comment "List, Set and Map each have seq()" becomes "List, Set, Map and every collection of std.collections have seq()".

**DOC-SPEC 8, purity rule:** "the order in which a `Map` or a `Set` is walked, which is not specified (section 13)" becomes "the order in which a `Map` or a `Set` is walked, and which entry its `pop` takes, neither of which is specified (section 13)".

**DOC-SPEC 5, "Closures", last item:** "the body of a library `update` method" becomes "the body of a library `update` or `update_all` method".

**DOC-SPEC 7, "No indexing syntax":** after "changes an element in place", add ", and `xs.update_all(fn(mut x) { ... })` changes every element".

**DOC-SPEC 10, Copies table, after `update`:**

| Operation | Buffers copied |
| --- | --- |
| `update_all` | What the rows above say for one change to the collection, and for each change the body makes to an item. None when the collection is empty |

**DOC-SPEC 15, lowering table, `Map`, `Set`, at the end:** "`pop` must not search from the first slot, which makes a drain quadratic, nor from where the last one stopped, which crowds the table when inserts come between. It looks at slots a large fixed step apart until one is in use, and moves a nearly empty table to a smaller one."

## Conformance

`next-case.sh` gives the numbers. Cases print sums or sorted lists unless order is the point.

| Case | Kind | Goes red when |
| --- | --- | --- |
| `run/…-pop-members` | accepts | A drain, `None` on empty, inserts while draining, or a `Map` entry is wrong |
| `run/…-pop-order-shared`, `agl-run/…-build-pop-order-shared` | accepts | The order depends on a second owner, or `run` and `build` differ under one seed; includes a shrink and a table from a constant |
| `agl-run/…-build-pop-copies-stats` | accepts, exact `copies` | A drain with one owner copies, a shared one copies more than once, or a `pop` of a shared empty one copies |
| Unit tests in `hash.rs` and both `table.rs` | | Slots visited per `pop` pass a small bound in a drain, in pop-and-insert at 3/4 full, after `remove` has cut half in walk order, or after shrinking. A copy count cannot see this |
| `test/…-pop-seeded` | accepts | The entry `pop` takes does not follow `--seed`, or `--explore` cannot replay it (as `test/1079`) |
| `check/…-pop-rejects` | rejects | A `let` receiver, a bare `s.pop()`, `m.pop(k)` without the hint, or `pop` on a sorted type passes |
| `run/…-update-all-members`, `agl-run/…-build-update-all-members` | accepts | `List`, `Map`, `return` in the body, nesting, a record with `ensures` or a refined item is wrong |
| `run/…-update-all-shared` | accepts | Another owner sees a change, or a body that reads the collection sees a new value |
| `agl-run/…-build-update-all-stats` | accepts, exact `copies` | One owner copies (0), or two owners copy more than the outer and each inner once |
| `agl-run/…-build-update-all-locked-trap` | accepts | After a trap the cell holds anything but the rule above |
| `check/…-update-all-rejects` | rejects | `fn(x)` without `mut`, `fn((k, mut v))`, a body with a value, `?` on a `Result`, a `let` receiver, `update_all` on any other collection passes; or the loop-variable error does not name it |
| `run/…-heap-lru-seq`, `agl-run/…` | accepts | An order is wrong, or a walk of an `Lru` changes what is dropped next |
| `check/…-seq-not-iterable` | rejects | The error does not name `.seq()` |

`check/1562-queues-rejected-uses` and `check/1588-lru-rejected-uses` call `seq` as unknown today; those lines go. `docs/decisions.md`: LNK-26 is amended, HM-15 ("a table never shrinks") now holds except for `pop`, and new rows record `at`, the shrink rule and the two orders. `copy_suite.rs` gains rows for each writer.

**Benchmark:** a kernel `bench/suite/worklist` with a Go twin: drain a set of 1,000,000, then 2,000,000 pops each followed by an insert on a set about 70% full, then `remove` of half in walk order and a drain. It stays outside the gate's fourteen programs.

**Guide** (the cap leaves about 15 bytes after #999). Add about 304 bytes:

> `s.pop()` and `m.pop()` take out any one item or `(key, value)`: drain with `while let Some(x) = s.pop()`.
>
> A `for` variable is a copy. `rows.update_all(fn(mut r) { r.push(0) })` changes every item in place; on a `Map` the body is `fn(k, mut v)`. The types of `std.collections` are walked with `.seq()`.

Cut 305:

- "`Map` and `Set` are in no order: `keys`, `values ..." becomes "`Map` and `Set` are in no order, and the next run may give another. Sort what you show, or use `collections.SortedMap` and `collections.SortedSet`, which keep their keys in order." (109)
- "An index or a position is a plain `Int` wherever ..." becomes "An index is a plain `Int`: `get`, `replace` and `remove` return `None` when it is negative or past the end, and `slice` clamps both bounds." (139)
- "A `Seq` is lazy and may be endless: `map ..." becomes "A `Seq` is lazy and may be endless; `to_list`, `fold`, `first` and a `for` loop run it." (57)

## PRs

| PR | Touches | After |
| --- | --- | --- |
| 1. `feat(check): walk Heap and Lru with seq` (#1019) | `collections.agli`, `types/infer.rs`, interpreter `seq.rs`, `emit/seq.rs` | Nothing. Can start now |
| 2. `feat(check): add pop to Map and Set` (#1015) | `prelude.agli`, `types/infer.rs`, `hash.rs`, both `table.rs`, `natives/coll.rs`, `emit.rs`, `emit/table.rs`, benchmark, guide | #997 and #999's PR 1, which edit the same files |
| 3. `feat(check): add update_all to List and Map` (#1016) | `prelude.agli`, `lower/body.rs`, `infer/member.rs`, `scope.rs`, `natives/coll.rs`, `emit/{list,table}.rs`, guide | #999's PR 1, and 2 |

## Review

- spec-reviewer (design): fix-then-ship. 5 MAJOR settled above: the search takes the step again, rule 8 promises only what one owner gets, the purity words are exact, two false sentences are gone, HM-15 and the seeded case are in. `pop_first`, `pop_last` and `update_all` beyond `List` and `Map` are cut: no issue asks for them
- spec-reviewer (review of `seq`, bc7a7e56): ship. 2 MINOR, both missing cases, added: `Lru.to_list`, and a loop that changes the collection it walks.
- rust-reviewer (review of `seq`, bc7a7e56): ship. 1 MINOR fixed: `agl-run/0347` now pins its allocations, so a walk that first gathers a list goes red.
- spec-reviewer (review of `pop`, 74976eb7): ship. 1 MINOR fixed: `run/0131` pops from what `union`, `intersect` and `minus` give.
- rust-reviewer (review of `pop`, 74976eb7): ship. 3 MINOR, all tests that a fault would pass, fixed: how often a loop that pops asks, that each pop goes on from the last one's slot, and that `s.pop(mut n)` offers no fix.
- spec-reviewer (review, 2e42a820): fix-then-ship. 2 MAJOR and 2 MINOR fixed
- rust-reviewer (review, 2e42a820): fix-then-ship. 1 MAJOR (a missing test) fixed
- spec-reviewer (review, d981d53e, round 2): fix-then-ship. 2 MAJOR fixed: advice that lost a proof made by a test, and nested loops that both named `update_all`
- rust-reviewer (review, d981d53e, round 2): ship
