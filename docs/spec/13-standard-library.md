# 13. Standard library

!!! note "Draft 0.1, revision 1020, copied 2 January 2027"
    This page is a copy of the specification's text and is not edited here.
    The specification states the language; aglet does not build all of it
    yet. [Status](../status.md) lists what is built, and each page under
    [The language in brief](../language/index.md) has a "Not built yet"
    section where aglet is behind.

The library offers one way to do each job, and every function that touches the world takes a capability or a resource. Signatures below use the notation of `api.agli`. Inside a module's listing its own types are unqualified; from outside they are `fs.Error`, `net.Port` and so on.

| Module | Phase | Holds |
| --- | --- | --- |
| Prelude | 1 | Built-in types and their methods. No import needed |
| `std.string`, `std.list`, `std.math`, `std.bytes` | 1 | Free functions that are not methods |
| std.collections | 1, provisional | Slots with typed ids, Deque, Heap, Lru, SortedMap and SortedSet |
| `std.time` | 1 | `Instant` and RFC 3339 text. UTC only |
| `std.json` | 1 | `Value`, parsing, and typed codecs |
| `std.task` | 1 | Channels, locked cells, `each` (section 11) |
| `std.testing` | 1 | Controls for the simulated world |
| `std.env` | 1 | The platform types: Platform, Os and Arch |
| `std.rand` | 1 | Two generators: Secure over the Rand capability, and Seeded, which is pure |
| `std.fs`, `std.net`, `std.http`, `std.proc` | 1 simulated, 2 real | Files, sockets, HTTP/1.1, child processes |
| `std.service` | 4, provisional | Services, `Reply`, supervisors |
| `std.sql` | 4, provisional | Pools and transactions |
| `std.c` | 2 | Types for foreign signatures (section 8) |
| `std.stream` | 1 | Readers and writers over any source or sink |

Three conventions hold throughout:

- A function that takes a function and decides how often to call it accepts only a pure function. No check of its own enforces this: a capability or a resource cannot reach such an argument (capability-storage-forbidden, closure-capability-capture-forbidden, closure-resource-capture-forbidden, resource-storage-forbidden), and a function that takes `Io` does not fit its type (type-value-mismatch).
- A function that calls its argument exactly once per item, in order, such as `task.each`, may take an impure function. A function that runs its argument once per outside event, such as `net.serve`, `http.serve` and `testing.host`, passes it `Io` as its first parameter; the handler gets the capability only this way, never by capture. For net.serve and http.serve it has the type the caller passed (section 8).
- Every operation that can block returns `Cancelled` in its error set.
- There are no default arguments, so a variant with more options is a second function with a longer name.

  **One test per variant.** A type with two variants has one test for each, named after the variant: `is_some` and `is_none` on `Option`, `is_ok` and `is_err` on `Result`. Each answers "is it this variant". The rule goes no further. A test that is not about a variant, such as `is_empty`, gets no partner, so there is no `is_not_empty`. When a call names a member the type does not have, the diagnostic lists the members of that type with the closest names and offers the nearest one as a review fix. A member is close when its optimal-string-alignment distance from the name is at most the larger of 1 and a third of the name's length, when the two share a prefix of three or more characters, or when they share a leading word and underscore, so `is_err` on an `Option` finds `is_none`. When no member is close, the diagnostic lists none and offers no fix. `String`, `List`, `Map` and `Set` offer `is_empty`.

  Why four tests and not two. Until 9 December 2026 the library had only `is_some` and `is_ok`. Four reasons changed that:
  1. **The missing pair is the frequent one.** In Gate round 1 the models wrote `is_none()` and `is_err()` nine times across five of twenty tasks, and never needed a hint for the two that existed. The user made the same point from experience: a test on an `Option` or a `Result` in an `if` is most often "there is no value" or "it failed". If only one of each pair were kept, it should be the negative one.
  2. **The positive pair is still needed.** These tests are for code that does not want the value. Code that wants it uses `?`, `match` or `guard let`. What remains is spread across both polarities, as the table below shows, so dropping either pair sends a frequent case back to `!`.
  3. **They are the names other languages share.** Rust has all four under these names. A model arriving from Rust guesses right, which follows the user's standing rule to prefer names that mainstream languages share.
  4. **It costs no new concept.** A reader who knows the variants knows the tests.

  | Use | Typical form |
  | --- | --- |
  | Nothing to bind, only presence matters | `if seen.get(key).is_none() { ... }` |
  | A test asserts failure | `t.check(parse("x").is_err())` |
  | A test asserts success | `t.check(save(doc).is_ok())` |
  | Keeping the values that are present | `items.filter(fn(i) { i.is_some() })` |

  This is not a claim that `!` is hard to read. The user rejected that argument, and the case above does not rest on it. Four tests would leave two spellings of each, `x.is_none()` and `!x.is_some()`, so the negated form is not canonical: `agl check` reports `format-negated-test-redundant` and `agl fix` writes the direct test. The user ruled on 9 December 2026 that this is a fix and not formatting, since it changes the code (section 14).

  **Where the library asks for `Natural`.** A parameter has a refined type only when the function has no other way to refuse a bad value. Three rules follow:
  1. An index or a position is an `Int` when the function already answers for a value that is out of range, by returning an `Option` or by clamping. `get`, `replace`, `update` and `remove` return `None` for a negative index, and `slice` clamps one to the start.
  2. A count, a size or an exponent stays `Natural` or `Positive`, because a negative one has no answer: `limit`, `skip`, `repeat`, `pow`, `max:`.
  3. A result that cannot be negative is always `Natural`, as `len`, `count` and `find` are. This costs the caller nothing, since a `Natural` is accepted wherever an `Int` is. That holds for a bare `Natural` only. Type arguments are invariant, so a caller that wants an `Option<Int>` or a `List<Int>` maps the `Option<Natural>` or `List<Natural>` it gets. `String.scalars` returns `List<Int>`, since a scalar value is a code point, used with `Int` arithmetic.

**Numbers and text.**

```text
pub type Natural = Int in 0..
pub type Positive = Int in 1..
pub type Byte = Int in 0..=255

// Every integer type T
fn abs(self) -> T                       // Int's gives Natural; traps on overflow
fn min(self, other: T) -> T
fn max(self, other: T) -> T
fn clamp(self; low: T, high: T) -> T

// Int
fn pow(self, exponent: Natural) -> Int
fn checked_div(self, divisor: Int) -> Option<Int>
fn checked_rem(self, divisor: Int) -> Option<Int>
fn to_float(self) -> Float
Int.parse(text: String) -> Option<Int>

// Ordering
fn reverse(self) -> Ordering

// Float: abs min max sqrt pow is_nan is_finite, and
fn round(self) -> Option<Int>           // None for NaN and infinities; also floor, trunc
Float.parse(text: String) -> Option<Float>

// String
fn len(self) -> Natural                 // scalar values
fn is_empty(self) -> Bool
fn contains(self, part: String) -> Bool
fn starts_with(self, prefix: String) -> Bool
fn ends_with(self, suffix: String) -> Bool
fn find(self, part: String) -> Option<Natural>
fn slice(self; from: Int, to: Int) -> String      // clamps to the text; a view
fn compact(self) -> String                // own storage of exactly this size
fn split(self, separator: String) -> List<String>
fn lines(self) -> List<String>
fn trim(self) -> String
fn upper(self) -> String
fn lower(self) -> String
fn replace(self; from: String, to: String) -> String
fn chars(self) -> List<Char>
fn scalars(self) -> List<Int>             // code points, for arithmetic
fn to_bytes(self) -> Bytes

// Char
Char.of(code: Int) -> Option<Char>      // None for a surrogate or a number out of range
fn is_alphabetic(self) -> Bool          // Unicode; also is_numeric is_alphanumeric is_whitespace is_uppercase is_lowercase
fn is_ascii_digit(self) -> Bool         // also is_ascii_alphabetic is_ascii_alphanumeric
fn to_digit(self; radix: Int) -> Option<Natural>    // None also for a radix outside 2 to 36
fn upper(self) -> String                // can be more than one character; also lower

// std.string
pub fn concat(parts: List<String>) -> String
pub fn from_chars(chars: List<Char>) -> String
pub fn join(parts: List<String>; separator: String) -> String
pub fn debug<T: Data>(value: T) -> String // in literal syntax

// Bytes
fn len(self) -> Natural
fn get(self, index: Int) -> Option<Byte>
fn slice(self; from: Int, to: Int) -> Bytes     // clamps; a view
fn compact(self) -> Bytes
Bytes.empty() -> Bytes
Bytes.zeroed(size: Natural) -> Bytes    // a buffer for read_into or a foreign call to fill
fn to_string(self) -> Option<String>        // None when not valid UTF-8
```

**What `String` positions cost.** In a built program, `slice` takes the same time wherever in the text its bounds fall. `len` takes constant time on ASCII text, and on other text once slicing has indexed it. The first calls may each read once the whole text that a view is taken from. `find` reads the text only as far as its match.

**Walking text.** `for c in s.chars()` visits each character, and `for (i, c) in s.chars().enumerate()` its position too, which `slice` takes. In a built program neither loop makes the list; `@noalloc` still refuses both.

```text
// std.math
pub let pi: Float
pub let e: Float
pub let inf: Float                      // positive infinity
pub let nan: Float
pub fn sin(x: Float) -> Float           // also cos, tan, asin, acos, atan; radians
pub fn atan2(y: Float; x: Float) -> Float
pub fn exp(x: Float) -> Float           // also ln, log2, log10
pub fn hypot(x: Float; y: Float) -> Float
pub fn gcd(a: Int; b: Int) -> Natural   // gcd(0, 0) is 0
pub fn lcm(a: Int; b: Int) -> Natural   // traps on overflow

// std.bytes
pub fn concat(parts: List<Bytes>) -> Bytes
pub fn join(parts: List<Bytes>; separator: Bytes) -> Bytes
pub fn to_hex(data: Bytes) -> String    // lower case
pub fn from_hex(text: String) -> Option<Bytes>      // either case; None on an odd length or a bad digit
pub fn to_base64(data: Bytes) -> String // standard alphabet, padded, as the JSON codec
pub fn from_base64(text: String) -> Option<Bytes>

// std.rand: two generators with the same method names
pub opaque type Secure                                // holds the Rand capability; its methods take self
Secure.from(source: Rand) -> Secure
fn hex(self; bytes: Positive) -> String               // Secure only: that many random bytes, as lowercase hex
fn token(self; bytes: Positive) -> String             // Secure only: the same, as URL-safe base64
fn uuid(self) -> String                               // Secure only: a version 4 UUID

// Seeded is pure and fast, and not for security. Secure has every method below
// except split, taking self where Seeded takes mut self
pub opaque type Seeded                                   // Data: copying it copies the stream
Seeded.from(seed: Int) -> Seeded
Seeded.from_entropy(source: Rand) -> Seeded           // a seed drawn from real entropy
fn int(mut self; low: Int, high: Int) -> Int          // inclusive, unbiased; requires low <= high
fn float(mut self) -> Float                           // 0.0 <= x < 1.0
fn bool(mut self) -> Bool
fn bytes(mut self, count: Natural) -> Bytes
fn pick<T>(mut self, items: List<T>) -> Option<T>     // None when empty
fn shuffle<T>(mut self, items: List<T>) -> List<T>
fn split(mut self) -> Seeded                             // an independent stream
```

**Collections.**

```text
// List<T>
fn len(self) -> Natural
fn is_empty(self) -> Bool
fn get(self, index: Int) -> Option<T>
fn first(self) -> Option<T>
fn last(self) -> Option<T>
fn push(mut self, item: T)
fn pop(mut self) -> Option<T>
fn replace(mut self, index: Int, item: T) -> Option<T>   // the old item
fn update<R>(mut self, index: Int, body: fn(mut T) -> R) -> Option<R>   // changes the item in place; None when there is none
fn update_all(mut self, body: fn(mut T) -> ())      // changes every item in place, first to last
fn remove(mut self, index: Int) -> Option<T>
fn append(mut self, more: List<T>)
fn slice(self; from: Int, to: Int) -> List<T>   // clamps; copies the range
fn contains(self, item: T) -> Bool      // T: Data
fn map<U>(self, f: fn(T) -> U) -> List<U>
fn filter(self, keep: fn(T) -> Bool) -> List<T>
fn fold<A>(self, start: A, step: fn(A, T) -> A) -> A
fn any(self, check: fn(T) -> Bool) -> Bool
fn all(self, check: fn(T) -> Bool) -> Bool
fn find(self, check: fn(T) -> Bool) -> Option<T>
fn sort(self) -> List<T>                // T: Ord; stable
fn sort_by<K: Ord>(self, key: fn(T) -> K) -> List<T>
fn reverse(self) -> List<T>
fn enumerate(self) -> List<(Natural, T)>
fn zip<U>(self, other: List<U>) -> List<(T, U)>
fn par_map<U>(self, f: fn(T) -> U) -> List<U>
fn seq(self) -> Seq<T>

// Map<K, V>. K: Data. keys, values, entries and seq come in no specified order
Map.from(pairs: List<(K, V)>) -> Map<K, V>               // a later pair's value wins; the key already present stays
fn len(self) -> Natural
fn is_empty(self) -> Bool
fn get(self, key: K) -> Option<V>
fn has(self, key: K) -> Bool
fn insert(mut self, key: K, value: V)   // an equal key already present stays; its value is replaced
fn update<R>(mut self, key: K, body: fn(mut V) -> R) -> Option<R>   // changes the value in place; None for a missing key
fn update_all(mut self, body: fn(K, mut V) -> ())   // changes every value in place, in no specified order
fn remove(mut self, key: K) -> Option<V>
fn pop(mut self) -> Option<(K, V)>      // takes out any one entry; None when empty
fn keys(self) -> List<K>
fn values(self) -> List<V>
fn entries(self) -> List<(K, V)>
fn seq(self) -> Seq<(K, V)>

// Set<T>. T: Data. to_list and seq come in no specified order
Set.from(items: List<T>) -> Set<T>
fn len(self) -> Natural
fn is_empty(self) -> Bool
fn has(self, item: T) -> Bool
fn insert(mut self, item: T)            // an equal item already present stays
fn remove(mut self, item: T)
fn pop(mut self) -> Option<T>           // takes out any one item; None when empty
fn union(self, other: Set<T>) -> Set<T>                  // also intersect, minus
fn to_list(self) -> List<T>
fn seq(self) -> Seq<T>

// Option<T>
fn is_some(self) -> Bool
fn is_none(self) -> Bool
fn or(self, fallback: T) -> T
fn map<U>(self, f: fn(T) -> U) -> Option<U>
fn and_then<U>(self, f: fn(T) -> Option<U>) -> Option<U>
fn ok_or<E>(self, error: E) -> Result<T, E>

// Result<T, E>
fn is_ok(self) -> Bool
fn is_err(self) -> Bool
fn ok(self) -> Option<T>                 // in test files only (section 9)
fn map<U>(self, f: fn(T) -> U) -> Result<U, E>
fn map_err<F>(self, f: fn(E) -> F) -> Result<T, F>
fn and_then<U>(self, f: fn(T) -> Result<U, E>) -> Result<U, E>
```

**Changing an item in place.** `xs.update(i, fn(mut x) { ... })` runs the body once on the item where it sits, and returns `Some` of the body’s result. When the index, key or id is missing, the body does not run and the result is `None`. `return` and `?` leave the body only, and the item keeps the changes made before them. When the body traps, the item keeps what the body left, as the value of a `Locked` cell does (section 11). A body that names the collection sees it as it was before the call. `Set`, `SortedSet` and `Heap` have no `update`, because a changed item could belong in another position. `Deque` has none because it has no access by position.

**Changing every item in place.** `rows.update_all(fn(mut row) { row.push(0) })` runs the body once on each item of a `List` where it sits. For a `Map` the body takes the key and then the value, `fn(k, mut v)`, and may change the value. It returns `()`, and `return` ends it for that item only. When the body traps, the items before keep their changes, that item keeps what the body left, and the rest are unchanged. A body that names the collection sees it as it was before the call. To stop early or to fail, loop over the indexes or the keys and call `update`. To build a new list from an old one, use `map`.

**Order in `Map` and `Set`.** Both are hash tables. They promise nothing about the order in which their entries are walked, and the runtime makes sure no program can come to depend on one. Eight rules follow:

1. In a running program the order differs from one process to the next. It is drawn from a seed chosen when the process starts.
2. Within one run, a map that has not changed is walked in the same order every time, so `keys()` and `values()` line up.
3. Under `agl test` the seed comes from the test’s seed. A test gives the same result on every run, a failure replays from its seed, and `--explore` varies the order, which finds code that depends on it.
4. A constant evaluated at compile time uses a fixed seed, so a build is reproducible.
5. Two maps with the same entries are equal and hash alike, whatever order they were built in. They may still be walked in different orders.
6. Output does not depend on the order. `std.json` writes a map’s entries sorted by the JSON text of their keys, and a set’s items sorted the same way. `string.debug` sorts in the same manner.
7. Code that needs an order asks for one: `m.keys().sort()`, or `collections.SortedMap` and `collections.SortedSet`, which are ordered by key.
8. `pop` takes out any one entry, and which one is no more specified than the order of a walk. It does not depend on whether the collection has another owner, and under `agl test` it follows the test’s seed. While the collection has one owner, a `pop` takes constant time on average over all the changes made to it, so `while let Some(x) = s.pop() { ... }` empties a set without searching it again for each item, and its body may insert more.

An earlier draft made `Map` a tree ordered by key. The user changed this on 22 December 2026: an unordered map promises less, most uses never need the order, and an ordered map can always be a second type in a library. The random order follows Go, which adopted it so that no program could rely on an order the language never promised. The cost is the exception to purity in section 8: a pure function that walks a map can return its items in another order in another process.

```text
// std.list
pub fn repeat<T>(item: T; count: Natural) -> List<T>
pub fn concat<T>(lists: List<List<T>>) -> List<T>
pub fn unzip<T, U>(pairs: List<(T, U)>) -> (List<T>, List<U>)
```

**Linked structures.** The language has no references, so a structure with a cycle or with two owners of one node is not built from pointers. A doubly linked list, a tree with parent links, a graph and a cache that orders its entries are built from ids into a collection. `std.collections` gives the id collection and the structures most programs want ready-made, so that each program does not invent its own. It also holds the ordered forms of the map and the set, since the prelude’s `Map` and `Set` have no order. Every type here is an ordinary value: it is copied on write, has no identity, and is `Data` when its contents are.

```text
// std.collections. Provisional
pub type Slots<T>                  // items addressed by ids
pub type Id<T>                     // Data. A slot number and a generation
pub type Deque<T>                  // a queue with two ends
pub type Heap<T>                   // T: Ord. A priority queue, smallest first
pub type Lru<K, V>                 // K: Data. A bounded map that drops the entry used longest ago

// Slots<T>
Slots.empty() -> Slots<T>
fn insert(mut self, item: T) -> Id<T>
fn get(self, id: Id<T>) -> Option<T>                       // None once the item is removed
fn has(self, id: Id<T>) -> Bool
fn replace(mut self, id: Id<T>, item: T) -> Option<T>      // the old item; None, and nothing stored, for a dead id
fn update<R>(mut self, id: Id<T>, body: fn(mut T) -> R) -> Option<R>    // changes the item in place; None for a dead id
fn remove(mut self, id: Id<T>) -> Option<T>
fn len(self) -> Natural
fn is_empty(self) -> Bool
fn seq(self) -> Seq<(Id<T>, T)>                            // in order of insertion

// Deque<T>
Deque.empty() -> Deque<T>
Deque.from(items: List<T>) -> Deque<T>
fn push_front(mut self, item: T)
fn push_back(mut self, item: T)
fn pop_front(mut self) -> Option<T>
fn pop_back(mut self) -> Option<T>
fn first(self) -> Option<T>
fn last(self) -> Option<T>
fn len(self) -> Natural
fn is_empty(self) -> Bool
fn seq(self) -> Seq<T>                                     // front to back

// Heap<T>
Heap.empty() -> Heap<T>
Heap.from(items: List<T>) -> Heap<T>
fn push(mut self, item: T)
fn pop(mut self) -> Option<T>                              // the smallest; equal items leave in the order pushed
fn peek(self) -> Option<T>
fn len(self) -> Natural
fn is_empty(self) -> Bool
fn seq(self) -> Seq<T>                                     // in the order pop gives them; the heap is not changed

// Lru<K, V>
Lru.sized(capacity: Positive) -> Lru<K, V>
fn get(mut self, key: K) -> Option<V>                      // counts as a use, so it takes mut self
fn peek(self, key: K) -> Option<V>                         // does not count as a use
fn insert(mut self, key: K, value: V) -> Option<(K, V)>    // the entry dropped to make room, if any
fn update<R>(mut self, key: K, body: fn(mut V) -> R) -> Option<R>   // changes the value in place; None for a missing key. Counts as a use
fn remove(mut self, key: K) -> Option<V>
fn has(self, key: K) -> Bool
fn len(self) -> Natural
fn seq(self) -> Seq<(K, V)>                                // from the one used longest ago; does not count as a use
```

```text
// std.collections, the ordered map and set. Provisional
pub type SortedMap<K, V>           // K: Ord. Walked in key order
pub type SortedSet<T>              // T: Ord. Walked in order

// SortedMap<K, V>
SortedMap.empty() -> SortedMap<K, V>
SortedMap.from(pairs: List<(K, V)>) -> SortedMap<K, V>     // a later pair's value wins
fn len(self) -> Natural
fn is_empty(self) -> Bool
fn get(self, key: K) -> Option<V>
fn has(self, key: K) -> Bool
fn insert(mut self, key: K, value: V)
fn update<R>(mut self, key: K, body: fn(mut V) -> R) -> Option<R>   // changes the value in place; None for a missing key
fn remove(mut self, key: K) -> Option<V>
fn first(self) -> Option<(K, V)>                           // the smallest key
fn last(self) -> Option<(K, V)>                            // the largest key
fn between(self; low: K, high: K) -> Seq<(K, V)>           // low <= key < high
fn keys(self) -> List<K>
fn values(self) -> List<V>
fn entries(self) -> List<(K, V)>
fn seq(self) -> Seq<(K, V)>

// SortedSet<T>: empty, from, len, is_empty, has, insert, remove, first, last, between, to_list, seq
```

A `SortedMap` is a tree, so two holders share most of it and a change copies only the path to the entry. Prefer it to `Map` for a large map that is passed around and changed by several holders, as well as where order matters.

Three rules govern an `Id`:

1. An id names one item for good. When the item is removed, its id is dead: `get` returns `None`, and the slot’s next occupant gets a new generation, so an old id never reaches a new item. This is the mistake that plain list indexes allow.
2. An id is typed by what it names, so an `Id<Node>` is not accepted where an `Id<Edge>` is wanted.
3. A copy of a `Slots` value keeps the same ids, so an id taken before a change still works in the copy. An id used with an unrelated `Slots` of the same item type is not detected: it returns `None` or another item.

```text
pub type Node = { name: String, parent: Option<Id<Node>>, children: List<Id<Node>> }

fn path(tree: Slots<Node>, start: Id<Node>) -> List<String> {
  var names: List<String> = []
  var at = Some(start)
  while let Some(id) = at {
    guard let Some(node) = tree.get(id) else { break }
    names.push(node.name)
    at = node.parent
  }
  return names.reverse()
}
```

**Sequences.** `List` methods are eager and return lists. Go through `seq()` to chain steps with no intermediate lists, to stop early, or to work with an unbounded source (section 7).

```text
// Seq<T>: building. List, Set, Map and every collection of std.collections have seq()
Seq.empty() -> Seq<T>
Seq.range(; from: Int, to: Int) -> Seq<Int>              // from, from + 1, ... to - 1
Seq.count_from(start: Int) -> Seq<Int>                   // unbounded
Seq.repeat(item: T) -> Seq<T>                            // unbounded
Seq.unfold<S>(start: S, step: fn(S) -> Option<(T, S)>) -> Seq<T>

// Seq<T>: adapters, which run nothing
fn map<U>(self, f: fn(T) -> U) -> Seq<U>
fn filter(self, keep: fn(T) -> Bool) -> Seq<T>
fn filter_map<U>(self, f: fn(T) -> Option<U>) -> Seq<U>
fn flat_map<U>(self, f: fn(T) -> Seq<U>) -> Seq<U>
fn limit(self, count: Natural) -> Seq<T>                 // the first count items
fn skip(self, count: Natural) -> Seq<T>
fn keep_while(self, keep: fn(T) -> Bool) -> Seq<T>       // stops at the first false
fn skip_while(self, drop: fn(T) -> Bool) -> Seq<T>
fn chain(self, more: Seq<T>) -> Seq<T>
fn zip<U>(self, other: Seq<U>) -> Seq<(T, U)>            // ends with the shorter
fn enumerate(self) -> Seq<(Natural, T)>
fn chunks(self, size: Positive) -> Seq<List<T>>          // the last chunk may be short

// Seq<T>: consumers, which traverse
fn to_list(self) -> List<T>
fn to_set(self) -> Set<T>                                // T: Ord
fn fold<A>(self, start: A, step: fn(A, T) -> A) -> A
fn count(self) -> Natural
fn first(self) -> Option<T>
fn last(self) -> Option<T>
fn find(self, check: fn(T) -> Bool) -> Option<T>
fn any(self, check: fn(T) -> Bool) -> Bool
fn all(self, check: fn(T) -> Bool) -> Bool
fn min(self) -> Option<T>                                // T: Ord; also max
fn split_first(self) -> Option<(T, Seq<T>)>              // one step by hand
```

A consumer on an unbounded `Seq` does not return unless an adapter such as `limit` or `keep_while` bounds it first. `take` is a reserved word, which is why the adapter is named `limit`. Adapters pull only what they need, in a fixed order: `limit(n)` never pulls item n + 1; `keep_while` and `skip_while` stop testing at the first false; `zip` pulls from `self`, then from `other`; `chain` pulls from `more` only once `self` has ended; `skip` and `chunks` pull nothing until a consumer asks for an item.

**Time and JSON.**

```text
// std.time
pub opaque type Duration                // a signed span in nanoseconds; implements Ord, Add, Sub and Show
pub fn ns(count: Int) -> Duration
pub fn us(count: Int) -> Duration
pub fn ms(count: Int) -> Duration
pub fn seconds(count: Int) -> Duration
pub fn minutes(count: Int) -> Duration
pub fn hours(count: Int) -> Duration

// Duration
fn times(self, count: Int) -> Duration
fn to_ms(self) -> Int
fn to_seconds(self) -> Float

pub opaque type Instant                 // implements Ord
fn plus(self, span: Duration) -> Instant
fn minus(self, span: Duration) -> Instant
fn since(self, earlier: Instant) -> Duration
fn to_rfc3339(self) -> String
pub fn parse_rfc3339(text: String) -> Option<Instant>

// Clock
fn now(self) -> time.Instant
fn sleep(self, span: Duration) -> Result<(), Cancelled>
fn after(self, span: Duration) -> Receiver<Instant>      // one message when the span has passed (section 11)

// std.json
pub type Value =
  | Null
  | Boolean(value: Bool)
  | Number(value: Float)
  | Text(value: String)
  | Array(items: List<Value>)
  | Object(fields: Map<String, Value>)
pub type Error = { message: String, path: String }
pub fn parse(text: String) -> Result<Value, Error>
pub fn encode<T: Json>(value: T) -> String
pub fn decode<T: Json>(text: String) -> Result<T, Error>
```

`encode` and `decode` work on any type that implements `Json` (type-json-not-satisfied), so an error union and another module's opaque type have no codec. A sum with a variant field named `tag` is error type-tag-field-forbidden at its declaration, since the field would collide with the tag. `json.Value` is written as the JSON it describes, not as a sum. `decode` rejects an object that names a member twice, ignores members the type does not name, and fails past 1,000 levels of nesting; the `path` of every `json.Error` is an RFC 6901 JSON Pointer to the value at fault. An implementation may limit how many distinct types one program uses a codec at; the limit is at least 4,096. The mapping is fixed:

| Type | JSON |
| --- | --- |
| Record | Object keyed by field name |
| Sum | Object with `"tag"` set to the variant name, plus the variant's fields |
| Newtype, refinement | The underlying value. `decode` checks the refinement |
| `Option<T>` | `null` or the value. When the value can itself be `null` (another `Option`, or a `json.Value`), `Some(x)` is the one-element array `[x]`. A missing field decodes as `None` |
| `List`, `Set`, tuple | Array |
| `Map<String, V>` | Object, for any key whose underlying type is `String`, refinements and newtypes included. Any other `Map` is an array of `[key, value]` pairs |
| `Int` | Number written in full. `decode` reads it exactly and rejects a fraction or a value out of range |
| `Char` | A string of one character; any other string is a decode error |
| `Bytes`, `Instant`, `Duration` | Base64 text, RFC 3339 text, integer nanoseconds |

**Files and network.**

**Streams.** A stream is anything that implements `stream.Source` or `stream.Sink`. Each has one working method. `stream.Reader` and `stream.Writer` own a source or a sink together with a buffer, and supply the convenient methods once. `read_line` and `read_until` work on the buffer and call the source only when it is empty. `peek(count)` consumes nothing, so it tops the buffer up: it calls the source while the buffer holds fewer than `count` bytes, growing the buffer past its size if it must, and gives fewer than `count` bytes only at the end of the stream.

```text
// std.stream
pub interface Source {
  fn fill(mut self, buffer: mut Bytes; max: Positive) -> Result<Option<Positive>, Error | Cancelled>   // None at the end
}
pub interface Sink {
  fn drain(mut self, data: Bytes) -> Result<(), Error | Cancelled>
  fn finish(take self) -> Result<(), Error | Cancelled>
}

pub type Error =
  | File(cause: fs.Error)
  | Net(cause: net.Error)
  | Ended                                  // the source ended before read_exact was satisfied
  | Failed(reason: String)

pub resource type Reader<S: Source>                    // owns the source and a buffer; implements Source
pub resource type Writer<K: Sink> requires finish      // owns the sink and a buffer; implements Sink
pub resource type Boxed                                // a source or a sink whose type is hidden
pub resource type Memory                               // a source over bytes already held

Reader.over(source: take S) -> Reader<S>
Reader.sized(source: take S; buffer: Positive) -> Reader<S>
Writer.over(sink: take K) -> Writer<K>
pub fn memory(data: Bytes) -> Memory

// Reader<S>
fn read(self; max: Positive) -> Result<Option<Bytes>, Error | Cancelled>       // None at the end
fn read_into(self, buffer: mut Bytes; max: Positive)
  -> Result<Option<Positive>, Error | Cancelled>                               // reuses the buffer's storage
fn read_exact(self, count: Positive) -> Result<Bytes, Error | Cancelled>
fn read_line(self) -> Result<Option<String>, Error | Cancelled>
fn read_until(self, delimiter: Byte; max: Positive) -> Result<Option<Bytes>, Error | Cancelled>
fn read_all(self; max: Positive) -> Result<Bytes, Error | Cancelled>           // bounded, never unbounded
fn peek(self, count: Positive) -> Result<Bytes, Error | Cancelled>             // does not consume
fn copy_to<K: Sink>(self, writer: Writer<K>) -> Result<Natural, Error | Cancelled>
fn boxed(take self) -> Reader<Boxed>
fn close(take self)                                                            // releases it early

// Writer<K>
fn write(self, data: Bytes) -> Result<(), Error | Cancelled>
fn write_string(self, text: String) -> Result<(), Error | Cancelled>
fn flush(self) -> Result<(), Error | Cancelled>
fn boxed(take self) -> Writer<Boxed>
fn finish(take self) -> Result<(), Error | Cancelled>                          // flushes, then finishes the sink
```

- **Code that accepts any stream** is generic over the source, as in `fn count_lines<S: stream.Source>(source: stream.Reader<S>)`. It is checked once and compiled for each source, with no indirect call.
- **A package makes its own stream** by declaring a resource type that holds another source and implementing `fill` for it. It gets its authority from the source it holds. A decoder or a TLS session is written this way.
- **`boxed()`** hides the source type behind one indirect call for each refill, so that a field of a resource type can hold a reader of any kind without a type parameter.
- **Errors.** A stream call returns `stream.Error`. The original `fs.Error` or `net.Error` is kept inside it and found with `find_cause`.
- **Copying.** `copy_to` uses the kernel's file-to-socket path when both ends are library types, and an ordinary loop otherwise.

```text
// std.fs
pub resource type File                  // implements stream.Source and stream.Sink
pub type Error =
  | NotFound(path: String)
  | Denied(path: String)
  | Exists(path: String)
  | Failed(reason: String)
pub type Entry = { name: String, size: Natural, is_dir: Bool, modified: time.Instant }

// Fs
fn read_string(self, path: String) -> Result<String, Error | Cancelled>
fn read_bytes(self, path: String) -> Result<Bytes, Error | Cancelled>
fn write_string(self, path: String; content: String) -> Result<(), Error | Cancelled>   // replaces atomically
fn write_bytes(self, path: String, content: Bytes) -> Result<(), Error | Cancelled>
fn list(self, path: String) -> Result<List<Entry>, Error | Cancelled>
fn stat(self, path: String) -> Result<Entry, Error | Cancelled>
fn remove(self, path: String) -> Result<(), Error | Cancelled>
fn make_dir(self, path: String) -> Result<(), Error | Cancelled>
fn rename(self; from: String, to: String) -> Result<(), Error | Cancelled>
fn open(self, path: String) -> Result<stream.Reader<File>, Error | Cancelled>
fn create(self, path: String) -> Result<stream.Writer<File>, Error | Cancelled>
fn dir(self, path: String) -> Fs
fn read_only(self) -> FsRead
fn add_only(self) -> FsAdd

// FsRead has read_string, read_bytes, list, stat and open, as on Fs
fn dir(self, path: String) -> FsRead

// FsAdd has write_string, write_bytes, make_dir and create, as on Fs,
// except that a path that exists is Err(Exists(path))
fn dir(self, path: String) -> FsAdd

// std.net
pub resource type Conn
pub resource type Listener
pub resource type Incoming              // the read side of a connection; implements stream.Source
pub resource type Outgoing              // the write side; implements stream.Sink
pub type Port = Int in 0..=65535
pub type Error =
  | Refused
  | Unreachable
  | Reset
  | Denied(host: String)
  | Failed(reason: String)

// Net
fn connect(self; host: String, port: Port) -> Result<Conn, Error | Cancelled>
fn listen(self; host: String, port: Port) -> Result<Listener, Error | Cancelled>
fn only(self; hosts: List<String>) -> Net
fn connect_only(self) -> NetConnect
fn listen_only(self) -> NetListen

// NetConnect has connect, as on Net
fn only(self; hosts: List<String>) -> NetConnect

// NetListen has listen, as on Net
fn only(self; hosts: List<String>) -> NetListen

// Listener
fn accept(self) -> Result<Conn, Error | Cancelled>
fn port(self) -> Port                    // the port it is bound to; the host's pick after listen on port 0

// Conn
fn split(take self) -> (stream.Reader<Incoming>, stream.Writer<Outgoing>)
fn reader(take self) -> stream.Reader<Incoming>          // for a connection that is only read

pub fn serve(io: C, listener: take Listener, handler: fn(C, take Conn) -> ())
  -> Result<(), Error | Cancelled>

// std.http
pub type Method = | Get | Post | Put | Patch | Delete | Head | Options
pub type Status = Int in 100..=599
pub type Request = { method: Method, url: String, headers: List<(String, String)>, body: Bytes }
pub type Response = { status: Status, headers: List<(String, String)>, body: Bytes }
pub type Error =
  | BadUrl(url: String)
  | Connect(cause: net.Error)
  | Protocol(reason: String)

pub fn send(net: NetConnect, request: Request) -> Result<Response, Error | Cancelled>
pub fn get(net: NetConnect, url: String) -> Result<Response, Error | Cancelled>
pub fn serve(io: C, net: NetListen; host: String, port: net.Port, handler: fn(C, Request) -> Response)
  -> Result<(), Error | Cancelled>
pub fn text(status: Status, body: String) -> Response
pub fn json<T: Json>(status: Status, value: T) -> Response   // sets content-type: application/json

// std.http, streaming bodies. Provisional
pub type ResponseHead = { status: Status, headers: List<(String, String)> }
pub resource type Body                  // implements stream.Source
pub resource type Responder

pub fn fetch(net: NetConnect, request: Request) -> Result<(ResponseHead, stream.Reader<Body>), Error | Cancelled>
pub fn upload<S: stream.Source>(net: NetConnect, request: Request, body: stream.Reader<S>)
  -> Result<Response, Error | Cancelled>
pub fn serve_streams(io: C, net: NetListen; host: String, port: net.Port,
  handler: fn(C, Request, stream.Reader<Body>, take Responder) -> ()) -> Result<(), Error | Cancelled>

// Responder
fn start(take self, head: ResponseHead) -> stream.Writer<net.Outgoing>
```

`net.serve` and `http.serve` run each connection or request in its own task behind an isolation boundary, and return when their scope is cancelled. An HTTP server is given its NetListen apart from its handler’s capability, so a handler can’t open a port unless its own type says so.

**Other capabilities and test controls.**

```text
// Env
fn get(self, name: String) -> Option<String>

// Env, continued; Platform, Os and Arch live in std.env
fn platform(self) -> env.Platform                         // the machine this program is running on
pub type Platform = { os: Os, arch: Arch }
pub type Os = | Linux | MacOs | Windows
pub type Arch = | X64 | Arm64

// Console
fn print(self, line: String) -> Result<(), Cancelled>
fn read_line(self) -> Result<Option<String>, stream.Error | Cancelled>   // None at end of input; Err(Failed) on text that is not UTF-8
                                                         // (the line is consumed) and on a failed host read, as Reader.read_line

fn print_only(self) -> ConsolePrint      // ConsolePrint has print, as on Console

// Rand has one method. std.rand builds everything else on it

// Secure randomness from the operating system; under simulation,
// SplitMix64 seeded from the test's seed
fn bytes(self, count: Natural) -> Bytes

// Log: debug, info, warn, error, each with a _with form
fn info(self, message: String)
fn info_with(self, message: String; fields: List<(String, String)>)

// Proc; Output and Error live in std.proc
pub type Output = { status: Int, stdout: Bytes, stderr: Bytes }
pub type Error =
  | NotFound(program: String)
  | Denied(program: String)
  | Failed(reason: String)
fn run(self, program: String; args: List<String>, stdin: Bytes) -> Result<Output, proc.Error | Cancelled>
fn only(self; programs: List<String>) -> Proc

// std.testing: each takes the simulated Io
pub fn file(io: Io, path: String; content: String)            // put a file in the in-memory file system
pub fn host(io: Io, name: String; handler: fn(Io, http.Request) -> http.Response)
pub fn program(io: Io, name: String; handler: fn(List<String>, Bytes) -> proc.Output)
                                                   // script a program for Proc; any other is Err(NotFound)
pub fn env(io: Io, name: String; value: String)
pub fn platform(io: Io, value: env.Platform)              // default: Linux on X64
pub fn stdin(io: Io, lines: List<String>)
pub fn stdin_failure(io: Io, reason: String)       // the console line read after the lines queued so far gives Err(Failed(reason))
pub fn advance(io: Io, span: time.Duration)               // move the virtual clock forward; a negative span traps (Contract)
pub fn log_lines(io: Io) -> List<String>
pub fn printed(io: Io) -> List<String>
pub fn stand_in<F>(io: Io, target: F; with: F)            // replaces a foreign function under simulation
pub fn handle<R>(io: Io) -> R                     // a foreign resource value, for a stand-in to return
```

**Platform.** `io.env.platform()` reports the operating system and the processor the program is running on. It is the only way to ask. There are no build tags, no conditional compilation and no platform constants, so every branch is checked on every target, and a pure function cannot depend on the platform. `Os` and `Arch` are closed sum types: a `match` on one is exhaustive, and a new target is a major change to `std.env`. Under simulation the platform is Linux on X64 unless a test sets it with `testing.platform`, so the branch for another system is tested on any machine.

**Randomness.** `std.rand` has two generator types with the same method names. They are different types, so one cannot be passed where the other is expected. `rand.Secure` is built from the `Rand` capability, which is the operating system's entropy and has one method, `bytes`. Use it for keys, tokens, identifiers and anything an attacker must not predict; a function that needs unpredictable values takes a `rand.Secure`. It holds a capability, so it is a second-class value (section 8). `rand.Seeded` is built from a seed and holds no capability. It is plain data, and the same seed gives the same sequence on every platform, so code that uses it is pure and can be repeated. Use it for simulation, sampling and shuffling, and never for secrets.

Under simulation a connection to a host that no test scripted fails with `Unreachable`, and a path no test created is `NotFound`. A host that `testing.host` scripted answers http only: `Net.connect` to it fails with `Refused`. A `testing.host` handler is not an isolation boundary: a trap in it ends the test, or reaches an enclosing `isolate`, as a trap in a `testing.program` handler does. Log output is one JSON object per line on standard error.

**Foreign types.** `std.c` holds the types that may appear in a foreign signature (section 8).

```text
// std.c
// C's fixed-width integers are the prelude's Int8, Int16, Int32, Int and UInt8 to UInt64
pub type Size = new UInt64
pub opaque type Str                                     // NUL-terminated text
Str.of(text: String) -> Option<Str>                       // None when the text holds a NUL
```

**Compiler-provided operations.** For every type that implements Data the compiler supplies `==`, hashing, `string.debug`, the JSON codecs and a test generator. It also supplies `.of` on refinements and `.value` on newtypes. None of them can be written or overridden by hand.

**Text formats.** `Show` on a `Float` writes the shortest text that reads back as the same value, and keeps `.0` on an integral value: `12.0`, `2.3333333333333335`. `string.debug` writes literal syntax: strings quoted, a character in single quotes, a record as `Type(field: value)`, a tuple as `(a, b)`. A value with no literal is written as an expression that builds it, in the collection's order: `Map.from([(k, v)])`, `Set.from([a])`, and `math.nan`, `math.inf` and `-math.inf` for the special floats of every width. `Bytes` is written `bytes.from_hex("0aff")`, which names the bytes exactly but has type `Option<Bytes>`. `Bytes` and the special `Float32` values, whose `math` forms have type `Float`, are the debug forms that do not read back as the same value. `json.encode` writes compact JSON with no spaces, and record fields in declaration order. `split` keeps empty pieces, and `replace` replaces every occurrence.

**Provisional modules.** `std.service` will hold the service loop, `Reply<T>` and supervisors sketched in the brief's section 10. `std.sql` will hold a connection pool and a transaction resource whose abandon action rolls back. A SQL statement must be a plain string literal, with values passed separately (type-sql-statement-invalid).
