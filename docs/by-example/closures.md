# Closures

A closure is a function written as a value: `fn(n) { n + 1 }`. It takes a
copy of each outside name it uses, at the moment it is made.

```rust title="AGL"
module app

import std.string

// `fn(Int) -> Int` is the type of a function from an `Int` to an `Int`.
fn apply_twice(step: fn(Int) -> Int, start: Int) -> Int {
  step(step(start))
}

// A function can return a closure. The closure keeps its own copy of
// `amount`, taken when the closure is made.
fn adder(amount: Int) -> fn(Int) -> Int {
  fn(n) { n + amount }
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  // A closure is `fn(params) { body }`. Here `n` is an `Int` because
  // `apply_twice` expects a `fn(Int) -> Int`.
  let tripled = apply_twice(fn(n) { n * 3 }, 2)
  io.console.print(f"{tripled}")?

  // A closure is a value: it can be bound to a name, called and passed on.
  let add_ten = adder(10)
  io.console.print(f"{add_ten(5)} {apply_twice(add_ten, 0)}")?

  // A closure captures by value. Assigning to `rate` afterwards does not
  // change what `with_tax` computes. Nothing gives `price` a type here,
  // so it is written out.
  var rate = 20
  let with_tax = fn(price: Int) { price + price * rate / 100 }
  rate = 50
  io.console.print(f"{with_tax(100)} at a rate of {rate}")?

  // `filter` and `map` take a closure, or a name bound to one.
  let prices = [100, 250, 40]
  let taxed = prices.filter(fn(p) { p >= 100 })
    .map(with_tax)
  io.console.print(string.debug(taxed))?
  return Ok(())
}
```

```text title="agl run"
18
15 20
120 at a rate of 50
[120, 300]
```

A closure cannot assign to a name it captured. The counter that Go by
Example builds from a closure is rejected.

```rust title="AGL, rejected"
module app

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  var count = 0
  let next = fn() {
    count = count + 1
    return count
  }
  io.console.print(f"{next()} {next()}")?
  return Ok(())
}
```

```text title="agl check"
src/main.agl:6:5-6:10: error[closure-capture-immutable] `count` is captured by this closure, which works on its own copy, so it cannot be assigned: return the new value from the closure instead
  related 4:7-4:12: `count` is bound here
  docs: agl explain closure-capture-immutable
```

The count goes in a `var` that a `for` loop or a `mut` parameter changes.

## Notes

- A closure body follows the rule for a function body: a single
  expression is the result, and a body with statements ends in `return`.
- A closure parameter with no type to take from its surroundings is
  `closure-parameter-type-missing`: write `fn(price: Int) { … }`.
- A closure cannot capture `io` or a part of it:
  `closure-capability-capture-forbidden`. A closure that prints takes the
  capability as a parameter.
- A closure cannot call itself: its name is not in scope inside its own
  body. A recursive function is declared with `fn` at module level.
- In Go a closure captures the variable, so two closures can share and
  change one counter. An AGL closure captures the value. Shared state is
  given up; a closure's result depends only on its arguments and on what
  it copied.

More: [Closures and iteration](../language/closures.md).

Next: [Recursion](recursion.md)
