# Labelled parameters

A `;` splits a parameter list in two. Parameters before it are positional.
Parameters after it are labelled, and every call writes the label.

```rust title="AGL"
module app

// Parameters before `;` are positional. Parameters after it are labelled
// at every call.
fn resize(name: String; width: Int, height: Int) -> String { f"{name} is {width} by {height}" }

// A `Bool` is always labelled, so the call says what `true` turns on.
fn title(text: String; shout: Bool) -> String {
  if shout {
    text.upper()
  } else {
    text
  }
}

// Two positional parameters may differ in type: the types tell them apart.
fn repeat(word: String, times: Int) -> String {
  var out = ""
  for _ in 0..<times {
    out = f"{out}{word}"
  }
  return out
}

// A list starting with `;` has only labelled parameters.
fn area(; width: Int, height: Int) -> Int {
  width * height
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(resize("logo", width: 800, height: 600))?
  io.console.print(title("quiet", shout: false))?
  io.console.print(title("loud", shout: true))?
  io.console.print(repeat("ab", 3))?
  io.console.print(f"{area(width: 4, height: 5)}")?
  return Ok(())
}
```

```text title="agl run"
logo is 800 by 600
quiet
LOUD
ababab
20
```

Two positional parameters of one type are rejected at the declaration,
before any call is written.

```rust title="AGL, rejected"
module app

fn area(width: Int, height: Int) -> Int {
  width * height
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(f"{area(4, 5)}")?
  return Ok(())
}
```

```text title="agl check"
src/main.agl:3:21-3:27: error[call-positional-type-duplicate] `height` has the same type as `width`, `Int`; two positional parameters must not share a type: label one after `;`
  related 3:9-3:14: `width` is declared here
  fix (review): label `height` after `;`
    3:19-3:20 -> ";"
  docs: agl explain call-positional-type-duplicate
```

`agl fix --review` changes the `,` to `;`, and each call then labels
`height`.

## Notes

- A call with a label missing, misspelled or out of order is
  `call-arguments-mismatch`. The message prints the signature the call
  has to match, and `agl fix` adds missing labels.
- Labels are written in declaration order. They name arguments; they do
  not reorder them.
- A positional `Bool` parameter is `call-bool-label-missing`.
- The rule costs longer calls. It buys a call that cannot swap a width
  and a height without the compiler or the reader seeing it.
- In Go, `resize("logo", 800, 600)` is the only form, and the reader
  opens the function to learn which number is the width. Go keeps calls
  short and leaves the names to the declaration; AGL repeats them at the
  call.

More: [Functions](../language/functions.md).

Next: [Multiple return values](multiple-return-values.md)
