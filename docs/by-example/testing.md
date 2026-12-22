# Testing

A test is a function named `test_…` that takes one `Test`, in a file
whose name ends in `_test.agl`. `agl test` checks the package, then runs
every test.

```rust title="AGL"
module app

// The code under test. It is private: a test file sees it anyway.
fn initials(name: String) -> String {
  var out = ""
  for word in name.split(" ") {
    out = f"{out}{word.slice(from: 0, to: 1).upper()}"
  }
  return out
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(initials("ada lovelace"))?
  return Ok(())
}
```

```rust title="src/main_test.agl"
module app

import std.testing

// A test is a function named `test_…` that takes one `Test`.
// `t.equal` compares two values and prints both when they differ.
fn test_initials_of_two_words(t: Test) {
  t.equal(initials("ada lovelace"), want: "AL")
  t.equal(initials("grace"), want: "G")
}

// `t.check` is for what `equal` cannot say. The reason prints on failure.
fn test_initials_are_upper_case(t: Test) {
  let got = initials("alan turing")
  t.check(that: got == got.upper(), reason: "lower-case initial")
}

// A test may return a `Result` and use `?`. An `Err` fails the test.
// `t.io` is a simulated `Io`: `main` prints into it, not to the terminal.
fn test_main_prints_the_initials(t: Test) -> Result<(), Cancelled> {
  main(t.io, [])?
  t.equal(testing.printed(t.io), want: ["AL"])
  return Ok(())
}
```

```text title="agl test"
ok    app.test_initials_of_two_words
ok    app.test_initials_are_upper_case
ok    app.test_main_prints_the_initials

3 tests: 3 passed, 0 failed
```

## Notes

- A test file starts with the same `module` line as the code it tests,
  and sees the private items of that module. No other file may use what a
  test file declares.
- `Test` may be named only in a `_test.agl` file. Elsewhere it is
  `test-type-forbidden`.
- Tests run in a simulated world. `t.io` has a console, a file system and
  a clock of its own, and `std.testing` sets them up and reads them back,
  so a test gives the same result on every run.
- A failed check prints `FAIL`, the place of the check and the `got:` and
  `want:` values. The run then exits with status 1. `agl test word` runs
  only the tests whose name contains `word`.
- In Go a test is `func TestXxx(t *testing.T)` in a `_test.go` file, run
  by `go test`, and a comparison is an `if got != want` with `t.Errorf`.
  A Go test reaches the real file system and clock unless the code was
  written to take them as interfaces; an AGL test cannot reach them.

More: [Tests](../language/tests.md).

Next: [Property tests](property-tests.md)
