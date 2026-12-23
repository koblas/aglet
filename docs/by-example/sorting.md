# Sorting

`sort` returns a sorted copy of a list. It works for any item type that
has `Ord`: the built-in `Int`, `Float` and `String`, and a program's own
type once it has a `cmp` method and an `impl Ord` line.

```rust title="AGL"
module app

import std.string

type Version = { major: Int, minor: Int }

// `sort` works on any item type that has `Ord`. `cmp` answers `Less`,
// `Equal` or `Greater`. This one compares `major`, then `minor`.
fn Version.cmp(self, other: Version) -> Ordering {
  match self.major.cmp(other.major) {
    Equal => self.minor.cmp(other.minor),
    order => order,
  }
}

impl Ord for Version

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  // `sort` returns a new, sorted list. `Int` and `String` have `Ord`.
  let letters = ["c", "a", "b"]
  io.console.print(f"strings: {string.debug(letters.sort())}")?
  // The list it was called on is unchanged.
  io.console.print(f"before:  {string.debug(letters)}")?

  let numbers = [7, 2, 4]
  let sorted = numbers.sort()
  io.console.print(f"ints:    {string.debug(sorted)}")?
  // `reverse` after `sort` gives the largest first.
  io.console.print(f"down:    {string.debug(sorted.reverse())}")?
  // A list is sorted when it equals its own `sort`.
  io.console.print(f"sorted:  {numbers == sorted} {sorted == sorted.sort()}")?

  let versions = [
    Version(major: 1, minor: 10),
    Version(major: 2, minor: 0),
    Version(major: 1, minor: 9),
  ]
  let names = versions.sort()
    .map(fn(v) { f"{v.major}.{v.minor}" })
  io.console.print(f"records: {string.debug(names)}")?
  // `Ord` also gives the type `<`, `<=`, `>` and `>=`.
  let newer = Version(major: 2, minor: 0) > Version(major: 1, minor: 10)
  io.console.print(f"newer:   {newer}")?
  return Ok(())
}
```

```text title="agl run"
strings: ["a", "b", "c"]
before:  ["c", "a", "b"]
ints:    [2, 4, 7]
down:    [7, 4, 2]
sorted:  false true
records: ["1.9", "1.10", "2.0"]
newer:   true
```

## Notes

- `sort` does not change the list it is called on. A bare `numbers.sort()`
  as a statement is `call-value-unused`.
- Sorting a list of a type with no `Ord` is `type-bound-not-satisfied`.
  [Sorting by key](sorting-by-key.md) sorts such a list without an `impl`.
- `sort` is stable: equal items keep their order.
- Strings sort as text: `"1.10"` comes before `"1.9"`. `Version` compares
  numbers, so 1.9 comes before 1.10.
- In Go `slices.Sort(numbers)` sorts the slice in place, and every holder
  of that slice sees the new order. `slices.IsSorted` tests a slice; AGL
  has no such function, and the program compares a list with its `sort`.

More: [Interfaces and generics](../language/interfaces.md).

Next: [Sorting by key](sorting-by-key.md)
