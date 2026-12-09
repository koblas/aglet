# Functions

A function signature states the type of every parameter and of the result.
Parameters before the `;` are positional. Parameters after it are labelled,
and every call writes the label: `area(width, height: height)`. Two
positional parameters of the same type are an error
(`call-positional-type-duplicate`), so a call never depends on the reader
remembering which `Int` comes first.

A body that is one expression, as in `area`, gives that expression as the
result. A body with statements, as in `describe`, gives its result with
`return`.

```rust title="AGL"
module app

fn area(width: Int; height: Int) -> Int {
  width * height
}

fn describe(name: String; width: Int, height: Int) -> String {
  let size = area(width, height: height)
  return f"{name}: {width} by {height}, area {size}"
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(describe("rug", width: 3, height: 4))?
  return Ok(())
}
```

```text title="agl run"
rug: 3 by 4, area 12
```

## Change it

Delete the word `return` on line 9, as you would in Rust, and run `agl check`:

<!-- agl: replace src/main.agl:9 `return ` with `` -->
<!-- agl: exit 1 -->
```text title="agl check"
src/main.agl:9:3-9:46: error[call-return-missing] this `String` is never used: a body with statements returns its result with `return`
  fix (safe): return it
    9:3-9:3 -> "return "
  docs: agl explain call-return-missing
```

The fix is marked `safe`, so `agl fix` applies it: you run `agl fix`, and
line 9 has its `return` again. A call that leaves the labels out,
`describe("rug", 3, 4)`, is `call-arguments-mismatch`.

The full rules are in [Functions](../language/functions.md).

Next: [Records](04-records.md)
