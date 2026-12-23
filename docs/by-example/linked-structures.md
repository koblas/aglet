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

// `insert` returns the id of the new item. An item changes by `get` and
// `replace`, which keeps its id.
fn add(tree: mut collections.Slots<Node>, name: String, parent: collections.Id<Node>)
  -> collections.Id<Node>
{
  let id = tree.insert(Node(name: name, parent: Some(parent), children: []))
  guard let Some(up) = tree.get(parent) else {
    return id
  }
  var changed = up
  changed.children.push(id)
  let _ = tree.replace(parent, changed)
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
impl Ord for Job {
  fn cmp(self, other: Job) -> Ordering {
    self.due.cmp(other.due)
  }
}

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

  // A key already there gets the new value, and nothing is dropped.
  io.console.print(string.debug(cache.insert(a, 0)))?
  io.console.print(string.debug(cache))?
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
None
Lru(capacity: 2, entries: [(Point(x: 3, y: 3), 6), (Point(x: 1, y: 1), 0)])
```

## Notes

- `get`, `replace` and `remove` return `None` for the id of a removed item,
  and `replace` then stores nothing.
- An id used with another table of the same item type is not detected: it
  gives `None`, or that table's item.
- `get`, `has`, `insert`, `replace` and `remove` take the same time whatever
  the size of the table. The first change to a table that shares its storage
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
  `Heap` has no `seq`: `pop` on a copy walks it in order.
- `Lru` needs a key type with `==`, and never asks for an order. Two `Lru`s are
  equal when they have the same capacity and hold equal entries in the same
  order of use. It has no `seq`.
- `std.collections` is provisional: its names may change. `SortedMap` and
  `SortedSet` are not built yet.
- In Go or Java the nodes hold pointers to each other. In Rust the same
  shape is a slot map from a library, or indexes into a `Vec`, where an old
  index can reach a new item.

More: [Types](../language/types.md) covers records and copies.

Next: [Ranges](ranges.md)
