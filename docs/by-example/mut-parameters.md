# Mut parameters

AGL has no pointers and no references. A function that changes its
caller's variable takes it as a `mut` parameter, and the call says `mut`
as well.

```rust title="AGL"
module app

type Counter = { name: String, hits: Int }

// A `mut` parameter is the caller's variable. An assignment here changes
// it there.
fn zero(count: mut Int) {
  count = 0
}

// The same holds for a record: `mut` lets the callee set its fields.
fn hit(counter: mut Counter) {
  counter.hits = counter.hits + 1
}

// A plain parameter is read only. `report` cannot change `counter`.
fn report(counter: Counter) -> String { f"{counter.name}: {counter.hits}" }

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  var count = 7
  // Values copy. `before` is its own `Int`, not a second name for `count`.
  let before = count

  // The call repeats `mut`, so a reader sees which argument may change.
  zero(mut count)
  io.console.print(f"before: {before}, count: {count}")?

  var visits = Counter(name: "home", hits: 0)
  hit(mut visits)
  hit(mut visits)
  io.console.print(report(visits))?

  // A field of a `var` can be passed as `mut` too.
  zero(mut visits.hits)
  hit(mut visits)
  io.console.print(report(visits))?
  return Ok(())
}
```

```text title="agl run"
before: 7, count: 0
home: 2
home: 1
```

A call that leaves out the `mut` is rejected.

```rust title="AGL, rejected"
module app

fn zero(count: mut Int) {
  count = 0
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  var count = 7
  zero(count)
  io.console.print(f"{count}")?
  return Ok(())
}
```

```text title="agl check"
src/main.agl:9:8-9:13: error[call-mode-marker-mismatch] the parameter `count` is `mut`: mark the argument `mut` at the call
  docs: agl explain call-mode-marker-mismatch
```

The call becomes `zero(mut count)`.

## Notes

- A `mut` argument is a `var`, a `mut` parameter, or a field of one.
  Passing a `let` binding as `mut` is `name-binding-immutable`.
- Assigning to a parameter that is not `mut` is `name-binding-immutable`
  too. A callee that wants a changed copy binds its own `var`.
- `mut` lasts for the call. Nothing can keep the access afterwards, so
  there is no address to store and nothing that can be `nil`.
- A method that changes its receiver declares `mut self`, and its call
  takes no marker. [Methods](methods.md) shows this.
- In Go, `func zero(count *int)` is called as `zero(&count)`, and the
  callee writes `*count = 0`. A Go pointer can also be stored, shared and
  compared with `nil`, which lets it build linked structures; an AGL
  `mut` parameter does none of that. `&count` and `*count` are
  `foreign-reference-pointer`.

More: [Functions](../language/functions.md).

Next: [Records](records.md)
