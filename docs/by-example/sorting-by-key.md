# Sorting by key

`sort_by` sorts a list by a key computed from each item. The function
given to it maps an item to its key, and the keys are compared.

```rust title="AGL"
module app

import std.string

type Person = { name: String, age: Int }

fn names(people: List<Person>) -> String {
  string.join(people.map(fn(p) { f"{p.name} {p.age}" }), separator: ", ")
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  // `sort_by` takes a function from an item to its key and sorts by the
  // keys. Here the key is the length of each word.
  let fruits = ["peach", "banana", "kiwi"]
  let by_length = fruits.sort_by(fn(fruit) { fruit.len() })
  io.console.print(string.debug(by_length))?

  // The items need no `Ord`: only the key does. `Person` has none.
  let people = [
    Person(name: "Jax", age: 37),
    Person(name: "TJ", age: 25),
    Person(name: "Alex", age: 72),
    Person(name: "Bo", age: 25),
  ]
  io.console.print(names(people.sort_by(fn(p) { p.age })))?

  // A negated key sorts the largest first.
  io.console.print(names(people.sort_by(fn(p) { -p.age })))?

  // `sort_by` is stable: items with equal keys keep their order. So two
  // keys are two calls, the minor key first: by age, then by name.
  let by_age_then_name = people.sort_by(fn(p) { p.name })
    .sort_by(fn(p) { p.age })
  io.console.print(names(by_age_then_name))?
  return Ok(())
}
```

```text title="agl run"
["kiwi", "peach", "banana"]
TJ 25, Bo 25, Jax 37, Alex 72
Alex 72, Jax 37, TJ 25, Bo 25
Bo 25, TJ 25, Jax 37, Alex 72
```

## Notes

- The key type needs `Ord`. `Int` and `String` have it.
- A tuple has no `Ord`, so `fn(p) { (p.age, p.name) }` as a key is
  `type-bound-not-satisfied`. Two keys are two `sort_by` calls, minor key
  first, or an `impl Ord` for the item type and [`sort`](sorting.md).
- `sort_by` returns a new list and leaves `people` unchanged.
- In Go `slices.SortFunc(people, func(a, b Person) int { return
  cmp.Compare(a.Age, b.Age) })` takes a function that compares two items
  and sorts in place. AGL's function takes one item and returns its key.
  `slices.SortFunc` does not promise to keep equal items in order
  (`slices.SortStableFunc` does); `sort_by` always does.

More: [Closures and iteration](../language/closures.md).

Next: [Command-line arguments](command-line-arguments.md)
