# Maps

A `Map<K, V>` holds one value for each key. It keeps its keys in order, so
a loop over a map visits them the same way on every run.

```rust title="AGL"
module app

import std.string

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  // `Map.from` builds a map from a list of `(key, value)` pairs.
  var stock = Map.from([("pears", 7), ("apples", 13)])
  io.console.print(string.debug(stock))?

  // `insert` adds a key, or replaces the value of one that is there.
  stock.insert("plums", 2)
  stock.insert("pears", 8)

  // `get` returns an `Option`: `None` for a missing key, never a zero.
  io.console.print(string.debug(stock.get("pears")))?
  io.console.print(string.debug(stock.get("figs")))?
  let figs = stock.get("figs").or(0)
  io.console.print(f"figs: {figs}, keys: {stock.len()}")?

  // `has` tests for a key. `remove` returns the value it took out.
  let key = "plums"
  io.console.print(f"has plums: {stock.has(key)}")?
  io.console.print(string.debug(stock.remove(key)))?

  // A `for` loop gives `(key, value)` pairs in key order, on every run.
  for (fruit, count) in stock {
    io.console.print(f"{fruit}: {count}")?
  }
  io.console.print(string.debug(stock.keys()))?

  // An empty map states its types. Counting is `get`, `or` and `insert`.
  var seen: Map<String, Int> = Map.from([])
  for word in ["to", "be", "or", "not", "to", "be"] {
    seen.insert(word, seen.get(word).or(0) + 1)
  }
  io.console.print(string.debug(seen))?
  return Ok(())
}
```

```text title="agl run"
Map.from([("apples", 13), ("pears", 7)])
Some(8)
None
figs: 0, keys: 3
has plums: true
Some(2)
apples: 13
pears: 8
["apples", "pears"]
Map.from([("be", 2), ("not", 1), ("or", 1), ("to", 2)])
```

## Notes

- `stock["pears"]` is `foreign-bracket-index`. Reading is `get`, and
  writing is `insert`.
- `get` returns `None` for a missing key. `or` supplies a default where one
  makes sense.
- `Map.from([])` with no annotation is `type-annotation-missing`.
- Only a `var` map changes. `insert` on a `let` map is
  `name-binding-immutable`.
- In Go `m["figs"]` gives the zero value for a missing key, and
  `v, ok := m["figs"]` tells the two cases apart. A `range` over a Go map
  visits keys in an order that changes from run to run. AGL's `get` always
  answers with an `Option`, and the order is the order of the keys.

More: [Closures and iteration](../language/closures.md) shows a map in a loop.

Next: [Sets](sets.md)
