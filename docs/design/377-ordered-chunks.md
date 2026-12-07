# 377: `Map` and `Set` in sorted chunks

**Implements:** DOC-SPEC 13 ("Collections": `Map.insert`, `Set.insert`, `remove`), DOC-SPEC 4 (`for` in key order), rev 507. **Issues:** #377 (SR-F2). **Decisions:** DI-4, SR-13, DI-F1. **Status:** built

No scout: the slice is one runtime representation, and its readers were listed in #377 and confirmed with `rg 'Value::(Map|Set)'` (30 sites in `agl-interp`).

## Scope

`Map.insert` and `Set.insert` are O(n) each: they `Vec::insert` into the one sorted vec behind `Value::Map`/`Value::Set`, so n inserts out of key order shift O(n²) items. `remove` has the same shape. This slice puts both behind a chunked sorted vec, so an insert or remove shifts O(B) items plus, on a split or merge, O(n/B) chunk headers.

Observable behaviour does not change for a `cmp` that is a total order: iteration order, which equal key or item stays (DOC-SPEC 13: "an equal key already present stays; its value is replaced"), `string.debug` and failure-report printing, JSON, `==`, `for`, `seq()`, union/intersect/minus.

Out of scope: a persistent (path-copying) tree, so a shared map still copies whole on its first `mut self` call as today (the copy probe keeps its meaning); `List.insert`/`remove`; anything in `agl-check`.

## Design

**`crates/agl-interp/src/ordered.rs` (new), no `Interp` in it.**
- `pub(crate) struct Ordered<T> { chunks: Vec<Vec<T>>, starts: Vec<usize>, len: usize }`, `#[derive(Clone)]`. `const B: usize = 64` (cap). `starts[c]` is the flat index of chunk `c`'s first item. Invariants: no chunk is empty; every chunk holds at most `B`; `starts` is the running sum of chunk lengths; `len` is the total; items in flattened order are sorted (for a total-order `cmp`) with no two equal.
- **Search is today's search, unchanged.** `find(&self, k, cmp: impl FnMut(&T, &K) -> Eval<Ordering>) -> Eval<Result<usize, usize>>` is `order::search`'s flat binary search over indices `0..len`, word for word: same midpoints, same `(stored, probe)` argument order, same `Ok`/`Err` index. Each midpoint maps to its item through `pos(index) -> Pos { chunk, off }`, a binary search of `starts` that calls no `cmp`. So the pairs `cmp` sees, how many times, and which equal entry `get` finds under a `cmp` that answers `Equal` to everything are exactly today's, whatever the chunk layout or insert history; step counts (TL-13, the step budget) do not move.
- **Compare first, then change.** Every compare happens in `find`; `insert_at(index, T)`, `remove_at(index) -> Option<T>`, `get(index)`, `get_mut(index)` (and `Pos` forms for cursors) never compare and never fail (out of range is `None` / no change, no panic). A trap in `cmp` therefore leaves the receiver whole.
- A chunk's capacity is fixed at `B` and never grows past it. `insert_at` into a full chunk splits it **before** taking the item: past the end of the last chunk the item starts a chunk of its own, before the start of the first chunk likewise, anywhere else the chunk splits in half. So runs in key order, up or down, fill their chunks. `remove_at` removes; an emptied chunk is dropped; a chunk below `B/4` joins a neighbour when the two fit in `B`, else the two even out. Only the first and last chunk may be thinner than `B/4`, so the directory stays at most `4n/B + 2`. Each insert or remove rewrites `starts` from its chunk on: O(n/B) word writes, no item moved. Per operation: O(log n) compares (as today), O(B) items moved, O(n/B) directory work.
- `from_sorted(Vec<T>)` cuts a sorted, de-duplicated vec into chunks of `B`; `iter()` flattens (`DoubleEndedIterator + ExactSizeIterator`, length from `len`); `into_items(self) -> impl Iterator<Item = T>`; `len`, `is_empty`; `next_pos(Pos)`.
- A probe counter `shifted(n)` (in `probe.rs`, read by `work_probe` or a sibling) adds the items each `insert_at`/`remove_at`/split/merge moves, chunk headers included.

**`Value`.** `Map(Arc<Ordered<(Value, Value)>>)` and `Set(Arc<Ordered<Value>>)`. The outer `Arc` keeps `Value`'s size and `owned()`'s copy probe. Arms that today share `Set` with `List` (`take_children`, `equal`, `write_debug`, `for_each`, `Cursor::Items`) split.

**Readers.** All work on the flattened order, never the chunk layout: two maps built in different insert orders have different chunk boundaries and compare equal.
- `value.rs`: `equal` zips `iter()`s after the `len` check; `write_debug` uses `iter()` (Map's `enumerate().rev()` works on the exact-size iterator); `take_children` drains every chunk of a unique `Ordered` onto the work list (`deep_maps_and_sets_drop` keeps passing).
- `natives/coll.rs`: `len`, `keys`, `values`, `entries`, `to_list` through `iter()`; `get`/`has`/`insert`/`remove` through `find` + the index calls with the existing `map_insert`/`set_insert` semantics (equal key: keep key, replace value; equal item: keep stored); `from`, `union`, `intersect`, `minus` build a sorted vec as today and end in `from_sorted`. `set_filter` uses `find` on the other set.
- `natives/seq.rs` `to_set`, `natives/json.rs` (encode iterates; decode ends in `from_sorted`).
- `seq.rs`: new `Cursor::SetItems { items: Arc<Ordered<Value>>, at: Pos }` beside `Items` (List only now); `Cursor::Entries` holds `Arc<Ordered<..>>` and a `Pos`; `take_values` pushes back a `Value::Set`/`Value::Map`.
- `eval.rs` `for_each`: Map and Set keep today's take-in-place behaviour (an item is moved out, and earlier ones blanked, once the loop's `Arc` is unique). `for_items` becomes generic over a small trait with an opaque position (`usize` for `Vec`, `Pos` for `Ordered`): `first`, `next`, `get`, `get_mut`. Positions stay valid because a unique buffer is changed only by the loop.

## Errors and recovery

No diagnostic. A trap in a package `cmp` during `find` ends the test through the trap path (design 034) at the `cmp`'s location, with the receiver unchanged. Nothing panics on any `cmp` answer: every index is checked.

## Spec gaps

- **Which pairs `cmp` sees, and how many times.** DOC-SPEC 13 does not say. The design keeps today's flat binary search (design review finding), so nothing observable changes and no decision row is needed; `test/0061-ordered-chunks` pins the path with a `cmp` that traps on any pair off it (`test_search_compares_the_pairs_it_did`).
- **Heap footprint (TL-3), decision SR-F2.** A chunk's capacity is fixed at `B` and never grows past it: a full chunk splits before it takes another item, and an insert past the last item or before the first starts a chunk of its own, so a run in key order, up or down, leaves full chunks; out-of-order inserts split in half and may use up to about twice the slots. The size at which `OutOfMemory` trips therefore depends on the insert history. Measured under `heap_mib = 4` (release): `Set<Int>` passes at 85,942 items inserted up or down and 64,901 scrambled; `Map<Int, Int>` at 43,081 up or down and 32,560 scrambled. The one sorted vec before passed at 65,290 and 32,560 in every order. An earlier build that let a chunk's buffer double past `B` before splitting trapped below 42,000 ascending `Set<Int>` items while descending passed at 80,000. `test/0062-ordered-chunk-footprint` pins that both directions fit the same heap.

## Conformance plan

This slice adds no rule and no code, so its cases are regression pins: **green on the base commit**, and they must stay green. The red test is the work count.

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `test/0061-ordered-chunks` | accepts | Hundreds of keys (many chunks): descending and scrambled `insert`; `remove` that thins every chunk and that empties a stretch; `==` of maps and sets built in different orders; `string.debug` of a multi-chunk map and set; JSON of `Map<Int, Int>` (pairs), `Map<String, Int>` (object), `Set<Int>` and a `json.Object` with over 64 fields, each encoded and decoded back; `for` over a local, over a call result (owned alone, items taken in place) and over a map the body changes; `seq()` walked twice and after the source changes; `union`/`intersect`/`minus` across chunks, `union` keeping the receiver's equal item; under a package `Ord` an equal key keeps the stored key and takes the new value, an equal item keeps the stored one; a `cmp` that traps on any pair off today's search path, met by `has`/`get`/`remove` (stays green only if the compare sequence is unchanged) |
| `test/1041-ordered-chunk-traps` | rejects | A `cmp` that traps when the value looked for is `Hot(-1)` (pins the `(stored, probe)` order), met through each search entry point on a multi-chunk value: `Map.insert`, `get`, `has`, `remove`, `Set.insert`, `has`, `remove`, `intersect`, `minus`; each fails at the `cmp`'s line. One failing `t.equal` on two multi-chunk maps pins the failure report's cut at 1000 bytes. One passing test shows other keys still work |
| `test/0062-ordered-chunk-footprint` | accepts | Under `heap_mib = 4`, a `Set<Int>` of 50,000 and a `Map<Int, Int>` of 25,000 built by inserts up and down both fit (decision SR-F2); before the fixed chunk capacity the upward runs trapped OutOfMemory |
| `crates/agl/tests/work.rs` | red → green | n = 5,000 front inserts, scrambled inserts and front removes on a `Map` and a `Set`: items moved per operation stay under `2·B`, not `~n/2` (red on base: 12,497,500 for front inserts). Plus `ordered.rs` unit tests: invariants after random insert/remove against a `Vec` model, chunk count bound |

## Review

- spec-reviewer (design, 3cab5638): fix-then-ship — 4 MAJOR fixed (flat-index search keeps today's compare sequence; 1041 covers every search entry point; `for` over an owned and a changing value; object JSON), 3 MINOR fixed (seq snapshot, footprint note, union and report cut)
- rust-reviewer (review, 5da32c09): fix-then-ship — 2 MAJOR (test gaps) fixed in 5aa530ae, 3 MINOR: module doc fixed, search `pos()` lookup and three cursor shapes accepted as is
- spec-reviewer (review, 5da32c09): fix-then-ship — 1 MAJOR (heap footprint by insert direction) fixed in 5aa530ae with decision SR-F2 and `test/0062-ordered-chunk-footprint`, 1 MINOR fixed; unrelated internal error filed as #424
- rust-reviewer (round 2, 5aa530ae): ship
