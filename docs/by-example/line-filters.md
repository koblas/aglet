# Line filters

A line filter reads standard input one line at a time and prints something
for each line. `io.console.read_line()` gives the lines, and `while let`
loops until they run out.

```rust title="AGL"
module app

import std.stream

// A line filter reads standard input, changes each line and prints the
// result. This one prints every line in capitals.
pub fn main(io: Io, args: List<String>) -> Result<(), stream.Error | Cancelled> {
  // `read_line` returns `Ok(Some(line))` for each line, without its line
  // ending, and `Ok(None)` at the end of the input. `while let` runs the
  // body for each `Some` and stops at `None`.
  while let Some(line) = io.console.read_line()? {
    io.console.print(line.upper())?
  }
  // A failed read, or a line that is not UTF-8, is an `Err`. The `?`
  // above passes it to `main`'s caller, so `main` names `stream.Error`.
  return Ok(())
}
```

A test feeds the program its input. The file sits beside `src/main.agl`:

```rust title="src/main_test.agl"
module app

import std.stream
import std.testing

// `testing.stdin` queues the lines the simulated console hands out, and
// `testing.printed` gives back what the program printed.
fn test_lines_come_out_in_capitals(t: Test) -> Result<(), stream.Error | Cancelled> {
  testing.stdin(t.io, ["hello", "filter"])
  main(t.io, [])?
  t.equal(testing.printed(t.io), want: ["HELLO", "FILTER"])
  return Ok(())
}
```

```text title="agl test"
ok    app.test_lines_come_out_in_capitals

1 test: 1 passed, 0 failed
```

Under `agl run` the same program reads the terminal or a pipe:
`printf 'hello\nfilter\n' | agl run` prints `HELLO` and `FILTER`.

## Notes

- `read_line` has three outcomes. `Ok(Some(line))` is a line, `Ok(None)`
  is the end of the input, and `Err` is a failed read.
- `while let` takes an `Option` and only the pattern `Some(name)`.
- The error of `read_line` is `stream.Error | Cancelled`, so the file
  imports `std.stream` to name it.
- `Console` is the capability for both directions: a function that takes
  one can read standard input and print.
- In Go a line filter is a `bufio.Scanner` over `os.Stdin`, a
  `for scanner.Scan()` loop, and a check of `scanner.Err()` after it. Go
  lets that last check be left out; in AGL the error arrives through the
  same `?` that reads the line.

More: [Control flow](../language/control-flow.md) covers `while let`.

Next: [Files](files.md)
