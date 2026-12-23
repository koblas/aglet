# Generics

A function or a type takes type parameters, written in `<...>` after its
name. A bound on a parameter states what the body may do
with a value of that type.

```rust title="AGL"
module app

import std.string

// A function takes type parameters in `<...>`. A bound says what the body
// may do with a `T`: here `Data`, the types that have `==`.
fn index_of<T: Data>(items: List<T>, target: T) -> Option<Natural> {
  for (i, item) in items.enumerate() {
    if item == target {
      return Some(i)
    }
  }
  return None
}

// A type takes type parameters too.
type Stack<T> = { items: List<T> }

// A method lists the parameters of its type after the type's name. These
// exist for every `Stack<T>`. `T` has no bound, so the bodies can only
// copy, store and pass on a `T`.
fn Stack<T>.push(mut self, item: T) {
  self.items.push(item)
}

fn Stack<T>.pop(mut self) -> Option<T> {
  self.items.pop()
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  // The type argument is inferred from the arguments: `T` is `String`.
  let position = index_of(["foo", "bar", "zoo"], "zoo")
  io.console.print(f"zoo is at {string.debug(position)}")?
  // It can be written out.
  let missing = index_of<Int>([1, 2, 3], 7)
  io.console.print(f"7 is at {string.debug(missing)}")?

  // Nothing in `Stack([])` decides `T`, so the annotation states it.
  var stack: Stack<Int> = Stack([])
  stack.push(10)
  stack.push(13)
  io.console.print(f"popped {string.debug(stack.pop())}")?
  return Ok(())
}
```

```text title="agl run"
zoo is at Some(2)
7 is at None
popped Some(13)
```

## Notes

- A body uses only what its bounds declare. Comparing two `T` values with
  `>` in a function that has no bound is `type-operator-not-defined`, and
  its message names the bound to add: `T: Ord`.
- The prelude bounds are `Data` for `==`, `Ord` for `<` and `>`, and
  `Show` for an f-string placeholder. Two bounds are joined with `+`, as
  in `<T: Ord + Show>`.
- A call whose type argument does not meet a bound is
  `type-bound-not-satisfied`, reported at the call.
- A closure takes no type parameters.
- In Go the parameters go in square brackets, `func Index[S ~[]E, E
  comparable](s S, v E) int`, and a constraint is an interface. Go's
  `comparable` does the work of AGL's `Data`. Go's `Index` returns `-1`
  for a missing item; `index_of` returns `None`.

More: [Interfaces and generics](../language/interfaces.md).

Next: [Sequences](sequences.md)
