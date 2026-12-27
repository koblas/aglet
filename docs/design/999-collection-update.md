# 999: `update` on collections, and a check for get, change, put back

**Implements:** DOC-SPEC 13, 10 (Memory rule 3, Copies), 5 (closures), 14 (rewrites). **Invariants:** INV-5, INV-8. **Status:** reviewed. The spec text in the appendix is in the spec at rev 934.

## Scope

The owner settled the approach in #999: a method plus a check. **Line with #1000:** #999 reports one shape, in or out of a loop, where it can write the fix. #1000 reports every other copy in a loop and stays silent where #999 reports.

**Cost today**, release `agl build`, CPU time on a loaded machine:

| 20,000 inserts into one inner collection | Time | Buffer copies |
| --- | --- | --- |
| Set in a List: `get`, `insert`, `replace` | 0.23 s | 20,000 |
| List in a Map: `get`, `push`, `insert` | 0.07 s | 19,999 |
| Set taken out once, changed, put back once | under 0.01 s | 1 |

It is quadratic: 40,000 set inserts take 0.97 s.

## 1. Signatures

```
fn List<T>.update<R>(mut self, index: Int, body: fn(mut T) -> R) -> Option<R>
fn Map<K, V>.update<R>(mut self, key: K, body: fn(mut V) -> R) -> Option<R>
fn SortedMap<K, V>.update<R>(mut self, key: K, body: fn(mut V) -> R) -> Option<R>
fn Lru<K, V>.update<R>(mut self, key: K, body: fn(mut V) -> R) -> Option<R>
fn Slots<T>.update<R>(mut self, id: Id<T>, body: fn(mut T) -> R) -> Option<R>
```

`Some(r)` holds the body's result. `None` means the index, key or id is missing and the body did not run, as for `get` and `replace`. `body` has the shape of `Locked.with`'s. These forms check today on a stand-in function with this signature:

```
let _ = sets.update(i, fn(mut s) { s.insert(x) })             // ignore a miss
sets.update(i, fn(mut s) { s.insert(x) }).ok_or(NoRow(i))?    // a miss is an error
let last = rows.update(i, take_last).ok_or(NoRow(i))??        // the body can fail too
```

- #999's bare statement is `call-value-unused`; its fix writes `let _ =`. Ignoring an `Option<Result<..>>` is `call-discard-forbidden`, so a failing body cannot be dropped.
- Rejected: `Result<R, Missing>` (a new error for what the library calls `None`), `fn(T) -> T` (no result can leave), returning `()` (hides a miss).
- **Without it:** `Set`, `SortedSet` and `Heap`, because a changed item could need another position. `Deque`, because it has no access by position, so the slow shape cannot be written.
- **A missing `Map` key:** `get(k).or([])` then `insert(k, g)` creates the entry, and `update` does not. That is the group-by a model wrote in `g1/tasks/08-anagram-groups`. The fix adds the entry first (section 4, question 1).

## 2. Semantics

| Case | Rule |
| --- | --- |
| The collection, inside the body | Captured by value (CL-1), so it is the old value. The capture is a second owner: a right answer and a copy. Not an error, since INV-5 holds |
| Nested updates | Give `Option<Option<R>>` |
| `return`, `?` or a trap in the body | The element keeps the changes made so far. After a trap only a `Locked` cell can show it, since `io.isolate`'s literal works on copies; it matches TK-28 |
| Refined element | No new rule: `p = p + 1` on a `mut Percent` is `contract-refinement-not-proved` today. A type invariant of the element is judged at each change (TI-5), and that of a record holding the collection when `update` returns |
| Two owners | The first `update` copies the outer buffer once (for a SortedMap, the path to the entry), and the body's first write copies the element's buffer once. A miss copies nothing, and so does a `cmp` that traps in the lookup |
| Contracts | Neither `@noalloc` nor `@notrap`: it calls a function value (NA-3) |

Rejected: rolling back on a trap. It needs the second owner this method exists to avoid.

**A body that names `self` (found by probe).** `self.rows.update(i, fn(mut r) { r.push(self.width) })` would copy `self.rows` on every call, because a closure captures all of `self`: with a stand-in, 1,000 calls made 1,005 copies, against 5 with `let k = self.k` bound first. So a literal written directly as `update`'s body captures the fields it names. Lowering binds each field path to a hidden local first. A method call on all of `self` in the body still copies. Rejected: narrowing every closure, because a stored one would hold fewer channel handles, and a program can see those released.

## 3. Keeping one owner

| Where | How |
| --- | --- |
| `agl run` | Look up; `owned(..)` on the collection; move the element out (from inside its stored `Option` for Slots and Lru); `call_mut`; put it back on `Ok` and on `Err`, as `Locked.with` does. No body can see the gap |
| Always-copy mode | The same code; `owned` copies each time, by design |
| `agl build` | Look up; make the collection unique; pass the body **the element's address in the buffer**. Nothing moves, so a trap needs no put-back. The address stays good because the caller's place is lent for the call |

- With one owner, no buffer is copied. A capturing body allocates its environment once per call, as any closure does.
- **Boxed items.** `Slots` stores an item as `Option<T>` and `Lru` an entry as `Option<(K, V)>`. When the item reaches an `Option` itself (`Node { parent: Option<Id<Node>>, .. }`), the payload sits in a counted box of its own (BK-12). A unique entries buffer can then still hold a shared box: after `let kept = t.get(a)`, a write through `t.update(a, ..)` would change `kept`. So for these two, when `boxed()` holds for the payload: make the box unique with `agl_rt_box_unique`, and pass the address inside it. `List` elements and `Map` and `SortedMap` entries are stored with no such wrapper, so the hazard stops there; boxed fields inside an item are made unique by the body's own writes (BK-61, BK-77).
- **Marking (GT-7):** what the body stores into storage that has crossed tasks must be marked, on a trap too. Passing the element as a `Written` makes `call_marking` and `mark_places` do both. Its `last` is the payload's box where there is one, else the buffer or tree node that holds the element.
- New runtime entries: `agl_rt_table_at` (find, `writable`, find again, since `writable` may rebuild under a new seed) and `agl_rt_tree_at` (path made unique). The other three use what exists.
- Rejected for `agl build`: move out and store back. It costs two moves and a landing pad.

## 4. The diagnostic: `format-element-copy-redundant`

**An error in the `format` area.** Only `agl check` reports that area, so `run`, `test` and `build` never stop on it, and `agl fix` rewrites it like the five rewrites of DOC-SPEC 14. Rejected: a `note`, which nothing emits today and an agent would pass over; and an error in another area, which would stop correct programs.

It is reported at the get when these stand next to each other in one block:

1. **Get:** `var s = C.get(k)` with `.or(D)`, `?` or `.ok_or(e)?`. Or `guard let Some(x) = C.get(k) else { E }`, then `var s = x`. Or a `match` statement with arms `None => { E }` and `Some(x) => { .. }`, where the `Some` arm holds `var s = x`, the changes and the put, and nothing else.
2. **Change:** statements that are each a `mut self` library call on `s` or a field of it, or an assignment to a field of `s`. At least one is a call that writes a List, Map, Set, Deque, Slots or Lru that no earlier statement here assigned. Arguments and right-hand sides are names, literals, field reads, operators, and calls that change nothing.
3. **Put:** `C.insert(k, s)`, `let _ = C.replace(k, s)`, or `let _ = C.insert(k, s)` for an Lru.

`C` is one place, of a type with `update`. `k` is one name, literal or field path. `D` is a name, a literal or an empty collection: `.or([a + 1])` traps on a hit today and would trap only on a miss.

| Get form | The fix writes |
| --- | --- |
| `.or(D)`, put by `insert` | `if !C.has(k) { C.insert(k, D) }` (`let _ = C.insert(..)` for an Lru), then `let _ = C.update(k, fn(mut s) { .. })` |
| `.or(D)`, put by `replace` | `let _ = C.update(..)`; a miss stored nothing before either |
| `?`, `.ok_or(e)?` | `C.update(..)?`, `C.update(..).ok_or(e)?` |
| `guard let`, `match` | `if C.update(..).is_none() { E }`, or `let _ = C.update(..)` when `E` is empty |

**`safe` or `review`.** The rewrite can differ in two ways, and either one makes the fix `review`:

- **A trap between the get and the put** used to leave `C` as it was. This cannot matter when the moved code cannot trap: arguments, right-hand sides and the `e` of `.ok_or(e)` are only names, literals and field reads, no changed record has an `ensures` clause, and no call runs a package's `cmp`. Nor does it matter when `C` is a local `var`, except for `.or(D)` with `replace`, which would skip the trap on a miss.
- **An item that is not `Data`** may hold a handle or a function value. Today `s` keeps that handle alive to the end of its block. With a `Receiver` in the item, a later `send` succeeds before the rewrite and gives `Closed` after it.

OutOfMemory and StackOverflow are left aside. If the edit would delete a comment, the report has no fix, as for the other rewrites.

**Silent** (#1000's cases):

- No collection is written: `item.qty = ..`, `counts.insert(w, n + 1)`. What counts is what is written, not what the element holds: changing only a number in a record that holds a Set copies no buffer.
- The element written is a SortedMap, SortedSet or Heap, where a change copies one path.
- `C`, `k` or a prefix of either changes, or `C` or a prefix of it is read, between get and put; or the put has another key. (`s.push(self.total())` reads all of `self`, so the fixed body would still copy.)
- `s`, `x` or `replace`'s old value is used elsewhere.
- A change statement has `?`, `return`, `break`, a branch, a loop, a function literal, or a capability, resource or task.
- An argument or right-hand side changes any variable, by a library call or the package's own: `s.push(q.pop().or(0))`. In a closure that is `closure-capture-immutable`.
- `.or(D)` with `insert`, where a record on `C`'s path has an `ensures` clause. The added `insert(k, [])` is judged by itself and can trap.

**One per root cause:** of nested gets, only the innermost has the shape, so only it is reported. After its fix the outer get, change, put back still copies the outer collection. That one is left to #1000. Nothing is reported when a statement in the shape already has an error.

## 5. Proposed spec text

Verbatim, with places, in the appendix.

## 6. Conformance, benchmark, guide

Rows for `docs/decisions.md`: field capture, the `safe` rule, the silent list.

`next-case.sh` gives the numbers at build time.

| Case | Kind | Goes red when |
| --- | --- | --- |
| `run/…-update-members` | accepts | A result, a miss, nesting, or `return` or `?` in a body is wrong on any of the five. The always-copy suite runs it too |
| `run/…-update-shared`, `agl-run/…-build-update-shared` | accepts | Another owner of the outer or inner collection sees the change. Holds `let kept = t.get(a)` then `t.update(a, ..)` on a `Node` with `parent: Option<Id<Node>>`, in a Slots and in an Lru |
| `agl-run/…-build-update-copies-stats` | accepts, `copies 0` | Any of the five copies with one owner, a body naming `self.width` included |
| `agl-run/…-build-update-shared-stats` | accepts, exact `copies` | For List and Map, more than outer and inner is copied (2); for the boxed Slots and Lru items, more than buffer, box and inner (3); or a miss copies |
| `agl-run/…-build-update-locked-trap` | accepts | A trap in a body inside `with` loses the element, or leaves it unmarked (`sanitize.sh thread`) |
| `agl-run/…-build-update-cmp-trap` | accepts | A `cmp` trap in `SortedMap.update`, inside `with`, changes the cell (TK-28) |
| `agl-run/…-build-update-invariant` | accepts | A record's `ensures` over the collection is not judged when `update` returns |
| `check/…-update-rejects` | rejects | `fn(n) { .. }` without `mut`, a `let` receiver, an unproved refined element, a bare statement (`call-value-unused`) or a discarded `Option<Result<..>>` (`call-discard-forbidden`) passes |
| `check/…-update-no-such-member` | rejects | `update` on a Set, SortedSet, Heap or Deque passes |
| `check/…-element-copy` | rejects | A get or put form above is missed, a nested pair is reported twice, or a comment in the shape is deleted by a fix instead of leaving none |
| `check/…-element-copy-silent` | accepts | Any line of the silent list is reported |
| `fix/…-element-copy` | accepts | A fix changes output, does not check clean, or is `safe` for a change that can trap or an item that is not `Data` |

`each_write_copies` in `copy_suite.rs` gains an `update` row.

**Benchmark.** `inventory` cannot catch the slow shape: with its take-out helper changed to `get`, copies went from 999 to 232,827, but CPU time stayed at 0.05 s, because each set is tiny. Add a kernel `bench/suite/groups` with a Go twin: 2,000,000 events into 1,000 lists in a `Map` and 1,000 sets in a `List`. By estimate the slow path moves gigabytes there, far past `compare.py`'s 15% bound. It stays outside the gate's fourteen programs, which change only by a ruling (BK-125).

**Guide.** 74 bytes are free. Add 283: the name with "(get, change, put back)" in the `format-…` list, and this after the `Map` and `Set` paragraph, plus a hidden `reject=` block:

> To change a collection held in another, use `update`: `let _ = m.update(k, fn(mut g) { g.push(x) })` changes it in place, and gives `None` for a missing key or index. A `get`, a change and an `insert` copy it whole each time.

Cut 224:

- "A count, a size or an exponent … `enumerate`'s index, are `Natural`." becomes "A count or a size (`limit`, `skip`, `repeat`, `pow`) is `Natural` or `Positive`. `len`, `count` and `find` return a `Natural`." (109)
- "`Int.parse` takes digits with an optional leading `-` and nothing else." (72)
- ", or chain `sort_by` calls, minor key first" (43)

## 7. Files, order, PRs

The spec text goes in first. Then three PRs, each opened after the one before merges:

| PR | Holds |
| --- | --- |
| 1. `feat(check): add update to List and Map` | `agl-check` `std/prelude.agli` and `lower/body.rs` (field captures); `agl-interp` `natives/coll.rs`; `agl-llvm` `emit.rs` (declarations) and `emit/{list,table,task}.rs`; `agl-rt` `table.rs`; cases; `bench/suite/groups` |
| 2. `feat(check): add update to SortedMap, Lru and Slots` | `std/collections.agli`, `types/std_sigs.rs`, `natives/{sorted,lru,collections}.rs`, `emit/{tree,lru,slots}.rs`, `agl-rt` `tree.rs`; cases |
| 3. `feat(check)!: report get, change, put back on a collection` | New `types/infer/element_copy.rs`, `codes.rs`, the guide, `docs/toolchain/diagnostics/format.md`, `g1/tasks/08`, `g1/tasks/28` and `run/0071-slots-tree-path`, which all hold the shape. `Fixes #999` |

**Overlaps.** Nothing here should need `agl-rt/src/{lib,sched,count,pool,text}.rs`. But the #997 branch also edits `agl-rt/src/table.rs` and `emit/task.rs` (where `update` joins `member_cost`), so start PR 1 after it merges. #997 and #1004 also edit `emit.rs`, where PRs 1 and 2 add one `declare` line each. `groups` can land in PR 1: `bench/run.py` and `compare.py` accept a program the base `agl` cannot build.

## Risks

- **Misses.** Not reported: code that checks the element between get and put (`if item.free < qty { return Err(..) }`), an argument that pops or draws from a generator, a group-by inside a record with an invariant, and the outer half of a nested change. The guide and #1000 carry those. PR 3 should count reports on the G1 programs and the benchmark suite.
- `fn(mut n) { n + 1 }` checks and changes nothing; `let _ =` hides the unused sum.
- `agl check` will fail on packages that pass today, hence `!` in PR 3.

## Questions for the owner

1. **Add an insert-or-change method to `Map`, such as `update_or(key, fallback, body)`?** Default: not now. The fix's `has`, `insert`, `update` costs no extra lookup when the key exists. Look again if cold programs keep writing group-by by hand.
2. **Is an error in the `format` area right for code that is correct but slow?** Default: yes, since it never stops a program from running.
3. **May this one `format` diagnostic carry a review fix?** Default: yes. The other choice is silence whenever the fix is not safe.
4. **Should the spec promise that `update` bodies capture only what they name?** The compiler may do it either way, since no program can see it. Default: yes, promise the cost. Without the sentence, another implementation could copy on every call and still be right.

## Seen, not filed

- `List.replace` in `agl build` copies a shared list even when the index is out of range: `let kept = rows`, then `rows.replace(9, [3])` on a two-item list, gives `copies 1`.

## Review

- spec-reviewer (design, round 1): fix-then-ship. One BLOCKER (boxed Slots and Lru items) and the diagnostic's fix rules, all addressed here.

## Review

- spec-reviewer (review, 811c3329): fix-then-ship, 1 MAJOR fixed.
- rust-reviewer (review, 811c3329): fix-then-ship, 1 MAJOR fixed.
- spec-reviewer (PR 2, 98da99c8): ship. 2 MINOR fixed: UP-6 says what the call limit does, and `agl-run/0359` pins the invariant of a record around the three types.
- rust-reviewer (PR 2, 98da99c8): ship, no findings. It confirmed an older fault in how a copied tree is marked, which gets a fix of its own.
- spec-reviewer (review, 9f2ea325): fix-then-ship, 2 MAJOR and 3 MINOR fixed in the fix pass after it.
- rust-reviewer (review, 9f2ea325): fix-then-ship, 3 MAJOR and 1 MINOR fixed in the fix pass after it.

## Appendix: spec text (applied at rev 934)

**DOC-SPEC 13**, listings: after `replace` in `List` and `Slots`, after `insert` in `Map`, `SortedMap` and `Lru`.

```
fn update<R>(mut self, index: Int, body: fn(mut T) -> R) -> Option<R>   // changes the item in place; None when there is none
fn update<R>(mut self, key: K, body: fn(mut V) -> R) -> Option<R>       // changes the value in place; None for a missing key
fn update<R>(mut self, key: K, body: fn(mut V) -> R) -> Option<R>       // Lru: the same, and counts as a use
fn update<R>(mut self, id: Id<T>, body: fn(mut T) -> R) -> Option<R>    // changes the item in place; None for a dead id
```

**DOC-SPEC 13**, "Where the library asks for `Natural`", rule 1: "`get`, `replace` and `remove`" becomes "`get`, `replace`, `update` and `remove`".

**DOC-SPEC 13**, new paragraph before "Order in `Map` and `Set`":

> **Changing an item in place.** `xs.update(i, fn(mut x) { ... })` runs the body once on the item where it sits, and returns `Some` of the body's result. When the index, key or id is missing, the body does not run and the result is `None`. `return` and `?` leave the body only, and the item keeps the changes made before them. When the body traps, the item keeps what the body left, as the value of a `Locked` cell does (section 11). A body that names the collection sees it as it was before the call. `Set`, `SortedSet` and `Heap` have no `update`, because a changed item could belong in another position. `Deque` has none because it has no access by position.

**DOC-SPEC 7**, "No indexing syntax", after its first sentence: "`xs.update(i, fn(mut x) { ... })` changes an element in place (section 13)."

**DOC-SPEC 5**, "Closures", at the end of its list: "- A function literal written directly as the body of a library `update` method (section 13) captures each field path it names, in literals inside it too, and a whole variable only where it uses the whole variable, as in `self.total()`. In `self.rows.update(i, fn(mut row) { row.push(self.width) })` it captures `self.width`, so `self.rows` gains no owner."

**DOC-SPEC 10**, Copies table, after "Mutating a Map or Set that has had several owners and now has one":

| Operation | Buffers copied |
| --- | --- |
| `update` | What the rows above say for a change to the collection, and for each change the body makes to the item. None when the index, key or id is missing |

**DOC-SPEC 14**, "Layout and rewrites": "Five rewrites of this kind exist, each reported with a safe fix" becomes "Six rewrites of this kind exist, each reported with a safe fix except as said below the table", and "the four below" becomes "the five below". New row, then a sentence below the table:

| Written | Diagnostic | `agl fix` writes |
| --- | --- | --- |
| `var s = m.get(k)?`, a change to a collection in `s`, `m.insert(k, s)` | `format-element-copy-redundant` | `m.update(k, fn(mut s) { ... })?` |

> `format-element-copy-redundant` is reported only when the get, the changes and the put stand next to each other and name the same collection and key. Its fix is a review fix when a trap between the get and the put could leave the collection in another state than before, or when the item can hold a handle or a function value.

**DOC-SPEC 14**, "Every name", `format` row: add `format-element-copy-redundant`.

**DOC-SPEC 16**, "Known gaps", the `std.collections` item becomes: "`std.collections` is provisional. `Heap` has no form ordered by a key or largest first, and no graph type is given."
- spec-reviewer (review, 1474ba18, round 2): fix-then-ship. 1 MAJOR fixed: a change that read another field of the collection's variable counted as a read, and the safe fix moved it to where it is none. 5,500 random functions found no other class, and no changed output
