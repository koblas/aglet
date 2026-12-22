# Option

A value that may be absent has the type `Option<T>`. It is `Some(value)`
or `None`. There is no `null` or `nil`: a `String` is always a string, and
the program cannot reach the value inside an `Option` without saying what
happens for `None`.

```rust title="AGL"
module app

type User = { name: String, email: Option<String> }

// A value that may be absent has the type `Option<T>`: `Some(value)` or
// `None`. The result type says the search can find nothing.
fn find_user(users: List<User>, name: String) -> Option<User> {
  users.find(fn(user) { user.name == name })
}

// `?` on an `Option` gives the value inside, or returns `None` from the
// function at once.
fn email_domain(users: List<User>, name: String) -> Option<String> {
  let user = find_user(users, name)?
  let email = user.email?
  return email.split("@").last()
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let ada = User(name: "ada", email: Some("ada@example.com"))
  let guest = User(name: "guest", email: None)
  let users = [ada, guest]

  // `match` reads an `Option`. Both cases need an arm.
  match find_user(users, "ada") {
    Some(user) => io.console.print(f"found {user.name}")?,
    None => io.console.print("no such user")?,
  }

  // `or` gives a fallback for `None`.
  for name in ["ada", "guest", "nobody"] {
    let domain = email_domain(users, name).or("none")
    io.console.print(f"{name}: {domain}")?
  }

  // `map` changes the value inside a `Some` and leaves a `None` alone.
  let shout = find_user(users, "guest").map(fn(user) { user.name.upper() })
  io.console.print(shout.or("nobody"))?
  let missing = find_user(users, "nobody")
  io.console.print(f"missing: {missing.is_none()}")?
  return Ok(())
}
```

```text title="agl run"
found ada
ada: example.com
guest: none
nobody: none
GUEST
missing: true
```

## Notes

- An `Option<Int>` is not an `Int`. Using one where the other is expected,
  as in `Int.parse(text) + 1`, is `type-value-mismatch`.
- `?` on an `Option` works only in a function that itself returns an
  `Option`. In a function that returns a `Result` it is
  `call-propagate-result-mismatch`: `ok_or(error)` turns the `Option`
  into a `Result` first.
- There is no `.unwrap()` (`foreign-unwrap-call`) and no `if let`
  (`foreign-if-let`). The ways out are `match`, `or`, `?` and
  [`guard let`](guard-let.md).
- `null`, `nil` and `undefined` are `foreign-null-value`.
- In Go absence is a `nil` pointer, or a second result as in
  `value, ok := users[name]`. Go lets the program use the pointer or the
  value without the check; AGL gives no path to the value that skips
  `None`.

More: [Types](../language/types.md).

Next: [Errors](errors.md)
