# Lists

A `List<T>` is an ordered run of values of one type that can grow. It is
the type AGL uses where Go uses a slice.

```rust title="AGL"
module app

import std.list
import std.string

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  // A list literal. The type is `List<String>`.
  let letters = ["a", "b", "c"]
  io.console.print(f"{string.debug(letters)} has {letters.len()} items")?

  // An empty list states its type. Only a `var` list can grow.
  var queue: List<String> = []
  queue.push("d")
  queue.append(["e", "f"])
  io.console.print(string.debug(queue))?

  // `get` returns an `Option`: there is no index that can go out of range.
  io.console.print(string.debug(queue.get(2)))?
  io.console.print(string.debug(queue.get(9)))?
  io.console.print(queue.get(9).or("nothing"))?

  // `replace` sets one item and returns the old one. `pop` takes the last.
  io.console.print(string.debug(queue.replace(0, "z")))?
  io.console.print(string.debug(queue.pop()))?
  io.console.print(string.debug(queue))?

  // `update_all` changes every item where it is.
  queue.update_all(fn(mut item) { item = f"{item}!" })
  io.console.print(string.debug(queue))?

  // `slice` takes `from` up to, not including, `to`.
  let numbers = [1, 2, 3, 4, 5]
  io.console.print(string.debug(numbers.slice(from: 1, to: 3)))?

  // Assigning a list copies it. Changing the copy leaves the first alone.
  var copy = numbers
  copy.push(6)
  io.console.print(f"{numbers.len()} and {copy.len()}")?

  // `==` compares item by item.
  io.console.print(f"{numbers == [1, 2, 3, 4, 5]}")?

  // `list.repeat` fills a list, and lists nest.
  let grid = list.repeat(list.repeat(0, count: 3), count: 2)
  io.console.print(string.debug(grid))?
  return Ok(())
}
```

```text title="agl run"
["a", "b", "c"] has 3 items
["d", "e", "f"]
Some("f")
None
nothing
Some("d")
Some("f")
["z", "e"]
["z!", "e!"]
[2, 3]
5 and 6
true
[[0, 0, 0], [0, 0, 0]]
```

## Notes

- `letters[0]` is `foreign-bracket-index`. `get` returns an `Option`, so
  the missing case is in the type and a bad index cannot trap.
- Only a `var` list changes. `push` on a `let` list is
  `name-binding-immutable`.
- `let empty = []` is `type-annotation-missing`: nothing says what the list
  holds.
- The name in `for item in queue` is a copy, so changing it is
  `name-binding-immutable`. `update_all` changes every item, and
  `queue.update(i, fn(mut item) { ... })` changes one.
- A list has no `Show`, so an f-string does not embed one. `string.debug`
  from `std.string` prints it.
- In Go `s = append(s, "d")` may or may not share storage with the old
  slice, and `t := s[1:3]` shares it, so a write through one can show in
  the other. An AGL list behaves as its own copy. Go has arrays of fixed
  length as well; AGL has only `List`.

More: [Closures and iteration](../language/closures.md) covers `map`, `filter` and
`fold`.

Next: [Maps](maps.md)
