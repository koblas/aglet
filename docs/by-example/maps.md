# Maps

A `Map<K, V>` holds one value for each key. It is a hash table: a loop visits
its entries in no promised order, and the order may change from run to run.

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

  // A `for` loop gives `(key, value)` pairs in no order. This one adds up.
  var total = 0
  for (_, count) in stock {
    total = total + count
  }
  io.console.print(f"total: {total}")?

  // To show the entries, sort the keys and look each one up.
  for fruit in stock.keys().sort() {
    io.console.print(f"{fruit}: {stock.get(fruit).or(0)}")?
  }

  // `update_all` changes every value where it is. The body gets the key too.
  stock.update_all(fn(fruit, mut count) {
    if fruit == "pears" {
      count = count * 2
    }
  })
  io.console.print(string.debug(stock))?

  // `pop` takes out any one entry, so this loop empties the map.
  var left = 0
  while let Some((_, count)) = stock.pop() {
    left = left + count
  }
  io.console.print(f"{left} taken out, {stock.len()} keys left")?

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
total: 21
apples: 13
pears: 8
Map.from([("apples", 13), ("pears", 16)])
29 taken out, 0 keys left
Map.from([("be", 2), ("not", 1), ("or", 1), ("to", 2)])
```

## Notes

- `stock["pears"]` is `foreign-bracket-index`. Reading is `get`, and
  writing is `insert`.
- `get` returns `None` for a missing key. `or` supplies a default where one
  makes sense.
- `keys`, `values`, `entries` and a `for` loop agree with each other on the
  order. `string.debug` and `json.encode` sort by the text of the keys, so
  their output is the same on every run. As text, `10` comes before `9`.
- `pop` returns `None` when the map is empty. Which entry it takes is not
  specified. It takes no key: `stock.pop("pears")` is
  `call-arguments-mismatch`, and `remove` is the method for one key.
- A key is any type that is `Data`: it needs no `Ord`.
- A program that reads entries in key order uses a `collections.SortedMap`:
  see [Linked structures](linked-structures.md#sorted-maps-and-sets).
- `Map.from([])` with no annotation is `type-annotation-missing`.
- Only a `var` map changes. `insert` on a `let` map is
  `name-binding-immutable`.
- In Go `m["figs"]` gives the zero value for a missing key, and
  `v, ok := m["figs"]` tells the two cases apart. AGL's `get` always
  answers with an `Option`. A `range` over a Go map has no promised order
  either, and the habit is the same: collect the keys and sort them.

More: [Closures and iteration](../language/closures.md) shows a map in a loop.

Next: [Sets](sets.md)
