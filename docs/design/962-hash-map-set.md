# 962: `Map` and `Set` as hash tables

**Implements:** DOC-SPEC 4 (type table), 8 (purity exception), 10 (Copies), 13 ("Order in `Map` and `Set`", rules 1 to 7), 15 (`Map`, `Set` lowering), rev 877. **Invariants at stake:** INV-10 (tests stay deterministic). **Status:** reviewed

## Scope

`Map` and `Set` become flat hash tables in `agl run` and `agl build`. The sorted types, `Heap` and `Lru.index` keep the tree. Closes #969. Not here: wider tree nodes (#968), generated test programs (#940).

## Flat table, not trie

Prototypes of both, type-erased as `agl-rt` is, `Map<Int, Int>` / `Map<String, Int>`, Apple M1 Max, ns per entry:

| 1M entries | insert | hit | miss | remove | one write to a shared map | bytes per entry |
| --- | --- | --- | --- | --- | --- | --- |
| flat | 101 / 151 | 28 / 66 | 31 / 62 | 39 / 80 | 1.6 ms / 21 ms, 50 / 67 MB copied | 50 / 67 |
| trie (32-way, compressed) | 175 / 250 | 45 / 93 | 41 / 80 | 207 / 262 | 2 µs, 1.2 KB copied | 28 / 36 |

At 100 entries: insert 38 against 53, hit 5.6 against 4.0, remove 21 against 120. Flat wins every sole-owner change by 1.4 to 6 times, and lookups once the map leaves the cache. The trie wins memory and shared writes, which DOC-SPEC 13 sends to `SortedMap`. Copy and allocation counts of a flat table do not depend on the seed, so `build-stats` cases stay exact.

## Design

**IR.** New `ValTy::TreeMap(K, V)` and `ValTy::TreeSet(T)`, which `tree_map` and `tree_set` in `linked_types` name; `Value::TreeMap` / `Value::TreeSet` hold today's `Ordered`. `ValTy::Map` / `Set` mean the hash table. The `Codec`, generator and shrinker of a sorted type get tree arms; those of `Map` and `Set` lose their `OrdBy`.

**Hash.** One function in both back ends, over words, with seed `s`:

- `mix(h, x)`: the 128-bit product of `h ^ x` and `0x9E3779B97F4A7C15`, its high half xored with its low half.
- `H(v, s)` is a word. A part contributes `mix(acc, H(part, s))`, never its own parts in a row.

  | Value | `H(v, s)` |
  | --- | --- |
  | Integer of any width, refined or not; `Instant`, `Duration`, `Seeded` | itself, sign-extended, or zero-extended when unsigned |
  | `Bool`; `()` | 1 or 0; 0 |
  | `Float`, `Float32` | the bits as a `Float`: NaN `0x7FF8000000000000`, `-0.0` as `0.0` |
  | `String`, `Bytes` | from `mix(s, len)`, its bytes eight at a time, little-endian, zero-padded |
  | Tuple | from `s`, each field |
  | Any named type: record, newtype, sum, `Option`, `Result`, `Id`, `Slots`, `json.Value` | from `mix(s, its TypeId)`; a sum's variant index; each field |
  | Error union | its member's |
  | `List` | from `mix(s, len)`, each item |
  | `Deque`, `Heap`, `SortedSet` | as named types; then the length and each item, bare |
  | `SortedMap` | as a named type; then the length and, for each entry, the key and the value |
  | `Lru` | as a named type; then the capacity, the length and, in order of use, each key and value |
  | `Map`, `Set` | `mix(mix(s, len), sum)`, `sum` the wrapping sum of the entries' `full` under the outer `s`, an entry of a `Map` as a pair |

  The `TypeId` tells the members of an error union apart; both back ends read it from one IR.
- `full(v, s) = mix(mix(s, H(v, s)), 0xD6E8FEB86659FD93)`, 0 replaced by 1. A slot stores `full(key)`, for a `Map` too.

`H` reads nothing `==` does not compare, so equal values hash alike. `list::mix` alone cannot be seeded: two words that flip bit 63 and bits 63 and 31 collide under every seed.

**Table.** One counted buffer `{ count, len, log2 of capacity, seed }`, then `capacity` slots of `{ hash, entry }`; hash 0 is an empty slot. An empty table has no slots. Capacity is a power of two, at least 4, doubled when `(len + 1) * 4 > capacity * 3`; it never shrinks, and no member reserves ahead.

- Home slot: the top `log2` bits of `rotate_left(hash, 7 * log2) * 0x9E3779B97F4A7C15`. It mixes in the capacity because entries put into a smaller table in walk order would otherwise all land in one run, and a loop that copies a map would be quadratic.
- Linear probing, each run ordered by (distance from home, hash), then, for unequal keys of one full hash, insertion: two instances of one generic type in one error union, or a chance in 2^64. Entries after the insertion point move up a slot; a removal moves the run back. But for that tie, the layout depends on the seed, the capacity and the entries alone, never on insertion order: three keys come in each of their six orders 9,940 to 10,057 times in 60,000 seeds, where first-come probing gave insertion order 25%. It also ends a miss early.
- The walk goes up the slots. `for` and `Seq` hold a slot cursor; both hold the value, so a change in the loop copies the table.

Both back ends follow this to the letter, so **the same seed gives the same walk order in `agl run` and `agl build`** (DOC-SPEC 15: a `run` case's output must match).

**Members.** A write looks the key up first. What changes nothing copies nothing, re-seeds nothing and grows nothing: `Set.insert` of an item present, `remove` of a key absent. Then a shared table is copied, and then a new entry may double it; replacing a value never does. `from`, `to_set` and `json.decode` insert into an empty table in the list's order. `a.union(b)` is `a`, with each item of `b` inserted in `b`'s order. `intersect` and `minus` insert into an empty table the items of `a` they keep, in `a`'s order.

**Writes.** Sole owner: in place, or rebuilt at twice the size. Shared: a new table, every entry retained before the old one is released, one `copied` count; if it must also grow, it is made once at the new size. A table made from a marked one (shared between tasks) is marked, and so is an entry stored into one (GT-7). `==` compares lengths, then looks each entry of one up in the other. The interpreter's `==` and `H` stay free of native recursion on deep values: matching slots go on the work list, and only a tie of full hashes compares in place. No `cmp` runs in a member, so none can trap: that is #969.

**Seeds.** The seed is stored in each table, because one table can be read under another's seed. The *current* seed goes into a table when it is made:

| Where | Current seed |
| --- | --- |
| Program with the real `Io` | 64 bits of OS entropy, drawn at process start; if the OS gives none, the clock and an address, since a program that uses no `Rand` must still start |
| Test, or simulated program | the first SplitMix64 output from state `seed ^ 0xA0761D6478BD642F`, taking nothing from the scheduler's, `Rand`'s or `forall`'s stream |
| Evaluating a module constant, in either mode and whenever it happens | `0xE7037ED1A0B428DB` |

A write that copies a table of another seed rebuilds it under the current one, so a `var` started from a constant does not keep the constant's order. `@c<id>` sets the fixed seed around `@ci<id>` and restores it, on unwinding too; an initializer is pure and cannot switch tasks, and one thread runs all tasks of a built program. In `agl run` each task has its own host thread and `Interp`, so the current seed lives in `World`, which the running task holds, and is passed to each member that makes or writes a table: no global, no thread-local. An `Interp` inside a constant passes the fixed one. `Lru` gains a hidden `seed` field, set by `sized`; its `==`, hash and debug leave it out.

**Sorted output.** `json.encode` and `string.debug` write each entry to text, then sort by the bytes of the key's text, ties by the whole entry's. So `10` comes before `9`, and `"a!"` before `"a"` (`!` sorts before `"`). An object's keys sort by their quoted, escaped text. A decoder finds duplicates by equality.

**Checker.** `Map` K and `Set` T need `Data`, `Seq.to_set` too (`type-data-not-satisfied`); their members leave `ORDERS` and API-10's `Ord` walk. `Map.get` stays `@noalloc` wherever `==` on the key is (NA-16): no `cmp` is asked.

**Generators.** `forall` keeps its draws; it drops a draw equal to an earlier one, by `==`. Shrinking walks the table.

## Errors and recovery

No new code. A bad key is one `type-data-not-satisfied` where `type-bound-not-satisfied` was.

## Spec gaps

| Id | Question | Reading |
| --- | --- | --- |
| HM-1 | Flat or trie (DOC-SPEC 16) | Flat, by the numbers above |
| HM-2 | Is the order the same in both modes | Yes, for one seed |
| HM-3 | "JSON text of their keys" when keys are numbers | Bytes of the text, so `10` before `9` |
| HM-4 | "`string.debug` sorts in the same manner" | By the debug text of the key or item; it has no JSON for every key |
| HM-5 | A build evaluates a constant at run time | Still under the fixed seed. Copying one to change it takes the current seed |
| HM-6 | `t.simulated(seed: n)`'s own seed | Does not change the order: a pure function belongs to no world |
| HM-7 | A type parameter with `Ord` alone as a key | Rejected: `Ord` does not give `Data` |
| HM-8 | `Id` as a key (LNK-7) | Accepted: the listing calls it `Data` |
| HM-9 | Copies table's tree row | `Map` and `Set` follow the general rows; the tree row is the sorted types' |
| HM-10 | Is the hash a defence against chosen keys | The seed is mixed into every step, but no promise is made |

Superseded: DI-2, SB-3 (keys), JS-5, TG-5, SR-F2, BK-14, GT-16, BK-103, BK-109, NA-17, LNK-7, LNK-25 and SR-12 for `Map` and `Set`, in new rows.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0178-hash-keys` | accepts | sum, tuple, record, list, `Id`, `K: Data` as keys; `to_set` |
| `check/1663-hash-key-not-data` | rejects | function key, `Seq` item, `K: Ord` alone, `to_set` on functions, one diagnostic each |
| `check/0179-hash-reads-noalloc` | accepts | `Map.get` in a `@noalloc` function, for a key whose `cmp` allocates |
| `run/0107-hash-walk-order` | accepts | walk order of the language's own kinds of key, alike in both modes; `keys` with `values`; constants |
| `run/0110-hash-walk-std-keys` | accepts | the same for std types and error unions; after `union`, `intersect`, `minus`, `to_set`, `json.decode`; in a spawned task |
| `run/0108-hash-equal-any-order` | accepts | rule 5, nested as keys; sorted JSON and debug |
| `run/0109-hash-calls-no-cmp` | accepts | #969: `from`, `from`, `to_set`, both list orders |
| `test/0103-hash-order-from-seed` | accepts | rules 2 and 3 |
| `test/0104-hash-order-in-worlds` | accepts | HM-6; `keys` with `values` over generated maps (`agl run` only: a build has no `t.simulated` or `t.forall`) |
| `test/1079-hash-order-explored` | rejects | an order-dependent test fails under `--explore`, naming its seed |
| `agl-run/0246-build-hash-copies-stats` | accepts | in place for one owner; one copy when shared |
| `crates/agl/tests/hash_suite.rs` | both | several seeds, both modes alike; constants the same under every seed; the real `Io` differs between processes |

Cases about the tree (chunks, footprint, `cmp` order, path copies) move to the sorted types. `agl-run/0205` gets a hashed route and `sanitize.sh` its seeded faults.

## Review

- spec-reviewer (design, 5520eb66): fix-then-ship. 5 MAJOR and 3 MINOR, all settled in this text: the hash table of kinds, the `TypeId`, the member algorithms, the seed's home in the interpreter, two more cases.
- spec-reviewer (review, f90ab438): fix-then-ship. 3 MAJOR and 1 MINOR, all fixed: the cut of a long failure report, lost cases for equal items, unrecorded choices (HM-11 to HM-16), the path of a second repeat.
- rust-reviewer (review, f90ab438): fix-then-ship. No memory fault. 1 MAJOR and 1 MINOR, both fixed: `forall` was quadratic in a set's length, and sorted text was copied once per nesting level.
- Seen after the fix pass: `agl run` made the text of every argument on each call of a function with `ensures`, which a large table made slow (4.0 s against 0.5 s for 1,000 calls over 20,000 entries). A read-only argument is now shown only when a clause is false, as in a build (`agl-run/1149-build-ensures-read-params`).
- rust-reviewer (round 2, 78152e6f): no fault in the fixes. 1 MAJOR recorded below, as a cost: a `mut` table under an `ensures`.
- Found by the count check of a new case, and fixed: a build never released the result of a function whose `ensures` is false or traps (`agl-run/1149`, `agl-run/1150-build-ensures-clause-traps-result`). `main` had it.

## Seen, not filed

- Taking the first item of a large `Set` and removing it, over and over, scans the emptied front each time. `SortedSet` or a `Deque` suits that.
- A table never gives memory back after removals.
- `s = s.union(other)` in a loop copies the whole table on each pass, where `insert` in a loop does not: the receiver is still held while the call runs.
- Order of release: `agl run` drops a table's entries last to first and a build first to last, as for a `List`. A `Map` of five senders dropped at once gave the same output and trace in both modes under four seeds: the ready tasks are listed by number.
- A function with `ensures` and a `mut` parameter prepares that argument's text on entry (BK-88). For a table that walks every entry, on each call: 4,000 calls that each insert take 1.75 s in `agl run`, against 0.05 s for a `mut List`. A build writes the whole text of either, as before.
