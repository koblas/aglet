# Linked structures

AGL has no references, so a tree with parent links or a graph is not built
from pointers. Its nodes live in a `collections.Slots<T>`, and name each
other by `collections.Id<T>`.

```rust title="AGL"
module app

import std.collections
import std.string

// A node names its parent and children by id, so the two directions do
// not own each other.
type Node = {
  name: String,
  parent: Option<collections.Id<Node>>,
  children: List<collections.Id<Node>>,
}

// Walks up from a node to the root. The walk stops at a dead id.
fn path(tree: collections.Slots<Node>, start: collections.Id<Node>) -> List<String> {
  var names: List<String> = []
  var at = Some(start)
  while let Some(id) = at {
    guard let Some(node) = tree.get(id) else {
      break
    }
    names.push(node.name)
    at = node.parent
  }
  return names.reverse()
}

// `insert` returns the id of the new item. `update` changes an item where it
// is, under the same id. A dead id gives `None`, and nothing changes.
fn add(tree: mut collections.Slots<Node>, name: String, parent: collections.Id<Node>)
  -> collections.Id<Node>
{
  let id = tree.insert(Node(name: name, parent: Some(parent), children: []))
  let _ = tree.update(parent, fn(mut up) { up.children.push(id) })
  return id
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  // An empty table states its item type.
  var tree: collections.Slots<Node> = collections.Slots.empty()
  let root = tree.insert(Node(name: "root", parent: None, children: []))
  let usr = add(mut tree, "usr", root)
  let bin = add(mut tree, "bin", usr)
  io.console.print(string.join(path(tree, bin), separator: "/"))?

  // `seq` gives each id with its item, in the order they were inserted.
  for (_, node) in tree.seq() {
    io.console.print(f"{node.name}, children: {node.children.len()}")?
  }

  // A copy keeps the ids. Changing it leaves the first tree alone.
  let before = tree
  let _ = tree.remove(usr)
  io.console.print(f"{tree.has(usr)} {before.has(usr)}")?

  // The next item uses the freed slot, under a new generation, so the old
  // id does not reach it.
  let opt = add(mut tree, "opt", root)
  io.console.print(string.debug(usr))?
  io.console.print(string.debug(opt))?
  io.console.print(f"{tree.has(usr)} {tree.has(opt)}")?
  io.console.print(string.join(path(tree, bin), separator: "/"))?
  return Ok(())
}
```

```text title="agl run"
root/usr/bin
root, children: 1
usr, children: 1
bin, children: 0
false true
Id(slot: 1, generation: 0)
Id(slot: 1, generation: 1)
false true
bin
```

An id is typed by what it names. An `Id<Edge>` is not accepted by a table of
nodes:

```rust title="AGL, rejected"
module app

import std.collections

type Node = { name: String }

type Edge = { label: String }

fn find(nodes: collections.Slots<Node>, id: collections.Id<Edge>) -> Option<Node> {
  nodes.get(id)
}
```

```text title="agl check"
src/main.agl:10:13-10:15: error[type-value-mismatch] expected `collections.Id<Node>`, found `collections.Id<Edge>`
  docs: agl explain type-value-mismatch
```

## Queues

A `collections.Deque<T>` is a queue with two ends, and a `collections.Heap<T>`
is a priority queue that gives its smallest item first.

```rust title="AGL"
module app

import std.collections
import std.string

type Job = { due: Int, name: String }

// `Heap` orders its items by `Ord`: here the smallest `due` leaves first.
fn Job.cmp(self, other: Job) -> Ordering {
  self.due.cmp(other.due)
}

impl Ord for Job

// The largest sum of `size` readings in a row. The window is a queue: a
// reading enters at the back and leaves at the front.
fn best(readings: List<Int>, size: Int) -> Int {
  var window: collections.Deque<Int> = collections.Deque.empty()
  var sum = 0
  var top = 0
  for n in readings {
    window.push_back(n)
    sum = sum + n
    if window.len() > size {
      sum = sum - window.pop_front().or(0)
    }
    top = top.max(sum)
  }
  return top
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(f"{best([3, 1, 4, 1, 5, 9, 2, 6], 3)}")?

  // Both ends take and give items.
  var line = collections.Deque.from(["b", "c"])
  line.push_front("a")
  line.push_back("d")
  let _ = line.pop_back()
  io.console.print(string.debug(line))?

  var jobs: collections.Heap<Job> = collections.Heap.empty()
  jobs.push(Job(due: 5, name: "report"))
  jobs.push(Job(due: 2, name: "backup"))
  jobs.push(Job(due: 5, name: "email"))
  jobs.push(Job(due: 1, name: "wake"))
  // `seq` gives the items in the order `pop` would, and takes none out.
  for job in jobs.seq().limit(2) {
    io.console.print(f"next: {job.name}")?
  }
  // `report` and `email` are equal under `cmp`, so they leave as pushed.
  while let Some(job) = jobs.pop() {
    io.console.print(f"{job.due} {job.name}")?
  }
  return Ok(())
}
```

```text title="agl run"
17
Deque.from(["a", "b", "c"])
next: wake
next: backup
1 wake
2 backup
5 report
5 email
```

## Caches

A `collections.Lru<K, V>` holds at most the number of entries it is made with.
An `insert` into a full one drops the entry used longest ago, and returns it.

```rust title="AGL"
module app

import std.collections
import std.string

type Point = { x: Int, y: Int }

// The number of steps from `p` to the origin, kept for the next call. `get`
// counts as a use, so it changes the cache: the parameter is `mut`.
fn steps(cache: mut collections.Lru<Point, Int>, p: Point) -> Int {
  guard let Some(known) = cache.get(p) else {
    let n = p.x.abs() + p.y.abs()
    let _ = cache.insert(p, n)
    return n
  }
  return known
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  // The capacity is a `Positive`, and the type is stated.
  var cache: collections.Lru<Point, Int> = collections.Lru.sized(2)
  let a = Point(x: 1, y: 1)
  let b = Point(x: 2, y: 2)
  for p in [a, b, a] {
    io.console.print(f"{steps(mut cache, p)}")?
  }

  // `b` was used longest ago, so it makes room. `peek` is not a use.
  let dropped = cache.insert(Point(x: 3, y: 3), 6)
  io.console.print(string.debug(dropped))?
  io.console.print(f"{cache.has(a)} {cache.has(b)} {cache.len()}")?
  io.console.print(string.debug(cache.peek(a)))?

  // `update` changes a value where it is, and counts as a use of its key.
  let twice = cache.update(a, fn(mut n) {
    n = n * 2
    return n
  })
  io.console.print(string.debug(twice))?

  // A key already there gets the new value, and nothing is dropped.
  io.console.print(string.debug(cache.insert(a, 0)))?
  io.console.print(string.debug(cache))?

  // `seq` walks from the entry used longest ago. It is not a use either.
  for (p, n) in cache.seq() {
    io.console.print(f"{p.x},{p.y}: {n}")?
  }
  return Ok(())
}
```

```text title="agl run"
2
4
2
Some((Point(x: 2, y: 2), 4))
true false 2
Some(2)
Some(4)
None
Lru(capacity: 2, entries: [(Point(x: 3, y: 3), 6), (Point(x: 1, y: 1), 0)])
3,3: 6
1,1: 0
```

## Sorted maps and sets

A `collections.SortedMap<K, V>` keeps its entries in key order, and a
`collections.SortedSet<T>` its items. Both are ordered by the `Ord` of the
key or item type.

```rust title="AGL"
module app

import std.collections
import std.string

// The sum of the readings from minute `start` up to and not including `end`.
fn total(log: collections.SortedMap<Int, Int>, start: Int; end: Int) -> Int {
  var sum = 0
  // `between` finds the first entry by search, and stops at `end`.
  for (_, reading) in log.between(low: start, high: end) {
    sum = sum + reading
  }
  return sum
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  // The entries stay in key order, whatever order they are given in.
  var log = collections.SortedMap.from([(30, 7), (10, 4), (20, 9)])
  io.console.print(string.debug(log))?
  io.console.print(f"{total(log, 10, end: 30)}")?
  io.console.print(string.debug(log.first()))?

  // A copy shares its storage. A change copies only the way to one entry.
  let before = log
  log.insert(15, 5)
  let _ = log.remove(30)
  // `update` changes the value of one key. The body gives no key to change.
  let _ = log.update(20, fn(mut reading) { reading = reading + 1 })
  io.console.print(string.debug(log.last()))?
  io.console.print(f"{log.len()} {before.len()}")?

  // A `SortedSet` holds each item once.
  let names = collections.SortedSet.from(["cat", "ant", "bee", "ant"])
  for name in names.seq() {
    io.console.print(name)?
  }
  return Ok(())
}
```

```text title="agl run"
SortedMap.from([(10, 4), (20, 9), (30, 7)])
13
Some((10, 4))
Some((20, 10))
3 3
ant
bee
cat
```

`between` takes `low` in and leaves `high` out. It is empty when `low` is not
below `high`.

A key type with no `Ord` is rejected:

```rust title="AGL, rejected"
module app

import std.collections

type Point = { x: Int, y: Int }

fn name_of(names: collections.SortedMap<Point, String>, p: Point) -> Option<String> {
  names.get(p)
}
```

```text title="agl check"
src/main.agl:7:41-7:46: error[type-bound-not-satisfied] `Point` does not implement `Ord`, which `collections.SortedMap`'s parameter `K` needs: pass a type that implements `Ord`
  docs: agl explain type-bound-not-satisfied
```

Which map or set to use:

| The program | Type |
| --- | --- |
| Looks up, adds and removes entries | `Map`, `Set` |
| Reads entries in key order, the first or last one, or a range of keys | `SortedMap`, `SortedSet` |
| Passes a large map or set around, where several holders each change their copy | `SortedMap`, `SortedSet` |

A `Map` and a `Set` are in no promised order, and the order may change from
run to run: a program that needs an order states it by using a sorted type.

## Notes

- `get`, `replace`, `update` and `remove` return `None` for the id of a removed
  item. `replace` then stores nothing, and the body of `update` does not run.
- `update` changes an item of a `Slots`, or a value of an `Lru` or a
  `SortedMap`, without copying it, unless another owner shares it. `Deque`,
  `Heap` and `SortedSet` have no `update`.
- An id used with another table of the same item type is not detected: it
  gives `None`, or that table's item.
- `get`, `has`, `insert`, `replace`, `update` and `remove` take the same time
  whatever the size of the table. The first change to a table that shares its storage
  with a copy copies the table.
- `Id` has `==` and no order, so it is not a `Map` key or a `Set` item.
  No type of `std.collections` has a JSON form.
- `Deque` pushes, pops and reads at either end in the same time whatever its
  length, but for a push that grows its storage. `Heap` takes a time that grows
  with the logarithm of its length to push and to pop.
- Two `Deque`s are equal when they hold equal items front to back. Two `Heap`s
  are equal when they give equal items in the same order.
- `Heap` needs an item type with `Ord`, and gives the smallest first. For the
  largest first, wrap the item in a type whose `cmp` compares the other way.
- `Lru` needs a key type with `==`, and never asks for an order. Two `Lru`s are
  equal when they have the same capacity and hold equal entries in the same
  order of use.
- `for` takes none of these types itself: call `seq()`, which copies nothing.
  Neither `Heap` nor `Lru` has a `to_list`: write `heap.seq().to_list()`.
- `SortedMap` and `SortedSet` take a time that grows with the logarithm of
  their length to read, insert and remove an entry. The first change to one
  that shares its storage with a copy copies only the path to that entry.
- Two `SortedMap`s, or two `SortedSet`s, are equal when they hold equal entries
  in the same order. When two keys are equal under `cmp`, the key stored first
  stays and the later value replaces the earlier one.
- `for` does not take a sorted type: `for (key, value) in map.seq()` walks one.
  `SortedSet` has no `union`, `intersect` or `minus`.
- `std.collections` is provisional: its names may change.
- In Go or Java the nodes hold pointers to each other. In Rust the same
  shape is a slot map from a library, or indexes into a `Vec`, where an old
  index can reach a new item.

More: [Types](../language/types.md) covers records and copies.

Next: [Ranges](ranges.md)
