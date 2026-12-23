# Records

A record is a type with named fields. It is what Go writes as a struct.
A record is a value: assigning or passing one copies it.

```rust title="AGL"
module app

// A record lists its fields by name. Each field has a type.
type Person = { name: String, age: Int }

// A record can hold another record. There is no embedding: the inner
// record is a field with a name.
type Employee = { person: Person, team: String }

// A function that builds a record is an ordinary function.
fn new_person(name: String) -> Person {
  Person(name: name, age: 42)
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  // The type's name is the constructor. Every field is labelled, in the
  // order of the declaration. No field can be left out.
  let bob = Person(name: "Bob", age: 20)
  // A field is read with a dot.
  io.console.print(f"{bob.name} is {bob.age}")?

  // A field of a `var` can be assigned. A field of a `let` cannot.
  var sean = new_person("Sean")
  sean.age = 51
  io.console.print(f"{sean.name} is {sean.age}")?

  // Assigning a record copies it. Changing the copy leaves `sean` alone.
  var twin = sean
  twin.name = "Shaun"
  io.console.print(f"{sean.name} and {twin.name}")?

  // Two records with equal fields are equal.
  let same = bob == Person(name: "Bob", age: 20)
  io.console.print(f"equal: {same}")?

  let lead = Employee(person: bob, team: "tools")
  io.console.print(f"{lead.person.name} leads {lead.team}")?
  return Ok(())
}
```

```text title="agl run"
Bob is 20
Sean is 51
Sean and Shaun
equal: true
Bob leads tools
```

## Notes

- A constructor call names every field, in the order of the declaration.
  `Person(name: "Bob")` and `Person("Bob", 20)` are both
  `call-arguments-mismatch`. No field has a default value.
- A record with one field takes its value without a label.
- Assigning to a field of a `let` is `name-binding-immutable`.
- A record has `==` from the start, and no text form: `f"{bob}"` is
  `type-bound-not-satisfied` until the program writes a `Person.show` method
  and `impl Show for Person`.
- In Go a struct literal may leave fields out, and each gets its zero
  value; `&person` gives a pointer that shares one struct. AGL has no zero
  values and no pointers: a record is whole when built, and a function
  changes a caller's record only through a `mut` parameter. Go embeds one
  struct in another to share its fields and methods; AGL has no embedding
  and no inheritance, so `lead.person.name` is written in full.

More: [Types](../language/types.md).

Next: [Methods](methods.md)
