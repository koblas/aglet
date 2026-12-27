# Sets

A `Set<T>` holds each value at most once. Like a map, it is a hash
table, and its members are in no promised order.

```rust title="AGL"
module app

import std.string

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  // `Set.from` builds a set from a list. A repeat is kept once.
  var primes = Set.from([5, 2, 3, 2])
  io.console.print(string.debug(primes))?

  // `insert` adds a member. Adding one that is there changes nothing.
  primes.insert(7)
  primes.insert(7)
  io.console.print(f"{primes.len()} members")?

  // `has` tests membership.
  io.console.print(f"has 3: {primes.has(3)}, has 4: {primes.has(4)}")?

  // `union`, `intersect` and `minus` each give a new set.
  let odds = Set.from([1, 3, 5, 7, 9])
  io.console.print(string.debug(primes.union(odds)))?
  io.console.print(string.debug(primes.intersect(odds)))?
  io.console.print(string.debug(primes.minus(odds)))?

  // `remove` takes a member out.
  primes.remove(2)

  // A `for` loop and `to_list` go through the members in no promised order.
  // Sort the list to show them.
  for prime in primes.to_list().sort() {
    io.console.print(f"{prime}")?
  }

  // `pop` takes out any one member. A set of things still to visit is
  // emptied this way, and the body may insert more.
  let links = Map.from([(1, [2, 3]), (2, [3, 4]), (3, [1]), (4, [])])
  var seen = Set.from([1])
  var to_visit = seen
  while let Some(page) = to_visit.pop() {
    for next in links.get(page).or([]) {
      if !seen.has(next) {
        seen.insert(next)
        to_visit.insert(next)
      }
    }
  }
  io.console.print(string.debug(seen))?

  // A set drops the repeats from a list, and the order of the list with them.
  let words = ["tea", "milk", "tea", "rice", "milk"]
  io.console.print(string.debug(Set.from(words).to_list().sort()))?
  return Ok(())
}
```

```text title="agl run"
Set.from([2, 3, 5])
4 members
has 3: true, has 4: false
Set.from([1, 2, 3, 5, 7, 9])
Set.from([3, 5, 7])
Set.from([2])
3
5
7
Set.from([1, 2, 3, 4])
["milk", "rice", "tea"]
```

## Notes

- `string.debug` sorts the members by their text, so its output is the same on
  every run.
- `insert` and `remove` return nothing. `has` is the test for membership.
- `pop` returns `None` when the set is empty. Which member it takes is not
  specified, so do not let a result depend on it.
- Only a `var` set changes. `insert` on a `let` set is
  `name-binding-immutable`.
- `union`, `intersect` and `minus` leave both sets as they were.
- In Go there is no set type: a program uses `map[string]struct{}` or
  `map[string]bool` and writes union and intersection as loops. AGL has the
  type and the three operations in the prelude.

More: [Closures and iteration](../language/closures.md) covers loops over a
collection.

Next: [Linked structures](linked-structures.md)
