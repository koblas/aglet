# Sequences

A `Seq<T>` is a lazy sequence of values. It computes an item only when a
loop or a consumer asks for it, so it can be endless. It is what Go writes
as an iterator.

```rust title="AGL"
module app

import std.string

// A `Seq<T>` is a lazy run of values: nothing is computed until something
// asks. `Seq.unfold` builds one from a state and a step. The step gives
// `Some((item, next_state))` to go on, or `None` to stop. This one never
// stops.
fn fibonacci() -> Seq<Int> {
  Seq.unfold((0, 1), fn((a, b)) { Some((a, (b, a + b))) })
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  // `for` runs a `Seq`. `break` ends an endless one.
  for n in fibonacci() {
    if n >= 10 {
      break
    }
    io.console.print(f"{n}")?
  }

  // Adapters such as `filter`, `map` and `limit` return a new `Seq` and run
  // nothing. `to_list` runs the chain, and `limit` bounds it.
  let evens = fibonacci().filter(fn(n) { n % 2 == 0 })
    .map(fn(n) { n * 10 })
    .limit(4)
  io.console.print(string.debug(evens.to_list()))?

  // `find` stops at the first match and computes no further.
  let big = fibonacci().find(fn(n) { n > 1000 })
  io.console.print(string.debug(big))?

  // `seq()` gives a `Seq` over a list. A `Seq` can be run again: each run
  // gives the same values.
  let words = ["ant", "bee", "cat"].seq()
  io.console.print(f"{words.count()} words")?
  io.console.print(string.debug(words.enumerate().to_list()))?
  return Ok(())
}
```

```text title="agl run"
0
1
1
2
3
5
8
[0, 20, 80, 340]
Some(1597)
3 words
[(0, "ant"), (1, "bee"), (2, "cat")]
```

## Notes

- Adapters (`map`, `filter`, `limit`, `skip`, `enumerate`) build a new
  `Seq` and run nothing. Consumers (`to_list`, `count`, `find`, `fold`)
  and a `for` loop run it.
- A consumer on an endless `Seq` does not return. `limit`, `keep_while`
  or a consumer that stops early, such as `find`, bounds it first.
- The first `n` items are `limit(n)`. `.take(n)`, `.iter()` and
  `.collect()` are `foreign-iterator-method`.
- The functions given to a `Seq` are pure: they take no capability, so
  they cannot print. Printing happens in the `for` loop.
- In Go an iterator is a function of type `iter.Seq[V]` that calls
  `yield` for each value, and `for v := range seq` runs it. AGL has no
  `yield` (`foreign-yield-statement`): `Seq.unfold` states the next item
  and the next state as a value. A Go iterator may do I/O as it runs; an
  AGL `Seq` cannot.

More: [Closures and iteration](../language/closures.md).

Next: [Option](option.md)
