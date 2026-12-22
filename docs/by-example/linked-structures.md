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

## Notes

- `get`, `replace` and `remove` return `None` for the id of a removed item,
  and `replace` then stores nothing.
- An id used with another table of the same item type is not detected: it
  gives `None`, or that table's item.
- `get`, `has`, `insert`, `replace` and `remove` take the same time whatever
  the size of the table. The first change to a table that shares its storage
  with a copy copies the table.
- `Id` has `==` and no order, so it is not a `Map` key or a `Set` item.
  Neither type has a JSON form.
- `std.collections` is provisional: its names may change. `Deque`, `Heap`
  and `Lru` are not built yet.
- In Go or Java the nodes hold pointers to each other. In Rust the same
  shape is a slot map from a library, or indexes into a `Vec`, where an old
  index can reach a new item.

More: [Types](../language/types.md) covers records and copies.

Next: [Ranges](ranges.md)
