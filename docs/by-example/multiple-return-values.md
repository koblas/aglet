# Multiple return values

A function returns one value. To return several, it returns a tuple, and
the caller takes the tuple apart with a pattern.

```rust title="AGL"
module app

import std.string

// A function returns several values as one tuple. `(Int, Int)` is the
// type of a pair of `Int`s.
fn divide(total: Int; by: Positive) -> (Int, Int) {
  (total / by, total % by)
}

// The parts of a tuple may differ in type.
fn longest(words: List<String>) -> (String, Int) {
  var best = ""
  for word in words {
    if word.len() > best.len() {
      best = word
    }
  }
  return (best, best.len())
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  // A tuple pattern in a `let` binds each part to a name.
  let (quotient, remainder) = divide(17, by: 5)
  io.console.print(f"17 / 5 = {quotient} remainder {remainder}")?

  // `_` takes the place of a part that is not needed.
  let (_, length) = longest(["fig", "banana", "kiwi"])
  io.console.print(f"longest has {length} letters")?

  // A tuple is a value. It can be bound whole and taken apart later.
  let pair = divide(9, by: 2)
  io.console.print(string.debug(pair))?
  return Ok(())
}
```

```text title="agl run"
17 / 5 = 3 remainder 2
longest has 6 letters
(4, 1)
```

## Notes

- A tuple has two or more parts and no field names. When the parts need
  names, a [record](records.md) says more.
- A tuple has no `Show`, so `f"{pair}"` is rejected. `string.debug(pair)`
  from `std.string` prints it.
- A name bound by a pattern and never used is `name-binding-unused`.
  `_` marks a part as unwanted.
- `divide` takes a `Positive` divisor. Dividing by an `Int` that may be
  zero is `contract-divisor-zero`.
- In Go, `func divide(a, b int) (int, int)` returns two values that exist
  only at the call: they cannot be stored as one. An AGL tuple is an
  ordinary value. Go's `(value, error)` pair is not written as a tuple in
  AGL: a function that can fail returns a `Result`, as
  [Errors](errors.md) shows.

More: [Types](../language/types.md).

Next: [Closures](closures.md)
