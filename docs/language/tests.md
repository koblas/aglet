# Tests

A test is a function named `test_…` that takes one `Test`, in a file whose
name ends in `_test.agl`. There is no `test` keyword and no attribute: the
file, the prefix and the signature identify a test. Tests run against a
simulated world, so the same test gives the same result on every run.

## The problem

A test that reads the real clock, the real disk or the real network fails on
some days and not on others. A Go test that sleeps for a second costs a
second. A Rust test of two threads passes a thousand times and fails once in
CI, and the failing schedule is gone. A test function with a misspelt name or
a missing `#[test]` is never run, and nothing says so.

AGL gives each test its own `Io` with a virtual clock, an in-memory file
system and a seeded scheduler, and it rejects a function in a test file that
is neither a test nor called by one. The cost is that the code under test
must take its capabilities as parameters, which
[Capabilities](capabilities.md) already requires.

## The form

`src/main.agl`:

```rust title="AGL"
module app

pub fn clamp(n: Int; low: Int, high: Int) -> Int {
  if n < low {
    low
  } else if n > high {
    high
  } else {
    n
  }
}
```

`src/main_test.agl`, beside it:

<!-- agl: file src/main_test.agl -->
```rust title="AGL"
module app

fn test_clamp_keeps_values_in_range(t: Test) {
  t.equal(clamp(5, low: 0, high: 10), want: 5)
  t.equal(clamp(12, low: 0, high: 10), want: 10)
  t.equal(clamp(-3, low: 0, high: 10), want: 0)
}

fn test_clamp_never_passes_the_top(t: Test) {
  t.forall<Int>(fn(each, n) {
    let c = clamp(n, low: 0, high: 10)
    each.check(that: c >= n.min(10), reason: "below the value")
  })
}
```

```text title="agl test"
ok    app.test_clamp_keeps_values_in_range
ok    app.test_clamp_never_passes_the_top

2 tests: 2 passed, 0 failed
```

<!-- agl: save form -->

A test file belongs to the same module as the files beside it, so it sees
their private items. It is left out of builds, and no other file may use an
item it declares.

## The methods of `Test`

| Method | Does |
| --- | --- |
| `t.equal(got, want: w)` | Compares two values of a data type and reports both when they differ |
| `t.not_equal(got, unwanted: u)` | Reports when the two are equal |
| `t.check(that: cond, reason: "…")` | For what `equal` cannot say |
| `t.fail("reason")` | Stops this test |
| `t.forall<T>(fn(each, value) { … })` | Runs the body with 100 generated values of `T`, or with every value when there are at most 1,000, each with its own `Test` |
| `t.io` | The simulated `Io` for this test |
| `t.simulated(seed: n)` | A second simulated `Io` with a fixed seed, which shares the test's clock |
| `t.system()` | The real `Io`, in integration test files only |

A failed check is reported and the test continues. A test fails when a check
on `t` failed, when it trapped, or when it returned `Err`: a test may return
`Result<(), E>` so that its body can use `?`.

## What a failure prints

The same tests, run against a `clamp` whose second branch returns `low`
instead of `high`, with two tests added:

<!-- agl: replace src/main.agl:7 `high` with `low` -->
<!-- agl: file src/main_test.agl -->
```rust title="AGL"
module app

fn test_clamp_keeps_values_in_range(t: Test) {
  t.equal(clamp(5, low: 0, high: 10), want: 5)
  t.equal(clamp(12, low: 0, high: 10), want: 10)
  t.equal(clamp(-3, low: 0, high: 10), want: 0)
}

fn test_clamp_never_passes_the_top(t: Test) {
  t.forall<Int>(fn(each, n) {
    let c = clamp(n, low: 0, high: 10)
    each.check(that: c >= n.min(10), reason: "below the value")
  })
}

fn test_clamp_of_a_parsed_number(t: Test) -> Result<(), String> {
  let n = Int.parse("twelve").ok_or("not a number")?
  t.equal(clamp(n, low: 0, high: 10), want: 10)
  return Ok(())
}

fn test_clamp_of_a_word(t: Test) {
  guard let Some(n) = Int.parse("twelve") else {
    t.fail("not a number")
  }
  t.equal(clamp(n, low: 0, high: 10), want: 10)
}
```

<!-- agl: exit 1 -->
```text title="agl test"
FAIL  app.test_clamp_keeps_values_in_range
      src/main_test.agl:5:3: t.equal: the values differ
          got:  0
          want: 10
FAIL  app.test_clamp_never_passes_the_top
      seed 0: replay with `agl test --seed 0`
      src/main_test.agl:12:5: t.check: below the value
      src/main_test.agl:10:3: t.forall: failed for 11 after 61 shrinks
FAIL  app.test_clamp_of_a_parsed_number
      returned Err("not a number")
        return trace:
          src/main_test.agl:17:11  ok_or
          src/main_test.agl:17:52  ?
FAIL  app.test_clamp_of_a_word
      src/main_test.agl:24:5: t.fail: not a number

4 tests: 0 passed, 4 failed
```

Each failure gives the file, line and column of the check. `t.equal` prints
the `got` and `want` values. A test that returned `Err` prints the error and
the path it took through each `?`. `agl test` exits with status 1 when any
test failed.

## Generated values

`t.forall<T>` derives a generator from the type `T`, for every type that
implements `Data`, and the generator respects refinements: a `Percent` is
always from 0 to 100. A tuple type gives several values at once, as in
`t.forall<(Int, Int)>(fn(each, (a, b)) { … })`.

A type with at most 1,000 values has each of them tried once. `Bool`, sums,
integer ranges, and tuples, records and options of these can be that small; a
type that holds a string, a `Char`, a float or a collection never is. Of any
other type, 100 values are drawn, and [contract tests](contracts.md#what-is-proved-and-what-is-checked-at-run-time) draw
their arguments by the same rules:

| An integer is | Share |
| --- | --- |
| The smallest of its range in the first run and the largest in the second | Two runs |
| The smallest or the largest of its range, or zero | 1 in 10 |
| An integer constant of the code under test, or the value one below or above it | Half of the rest |
| Anywhere in its range, small and large values alike | Half of what is left |
| Near zero, in a window that grows with each run | The others |

The code under test is the test function, or the function whose contract is
tested, with the functions it calls by name. A mistake at a threshold, `>` for
`>=` in `n >= 250_000`, is so found in nearly every run. A change to that code can
change the values a seed gives.

A failing value is shrunk before it is reported. In the output above the
runner found a failing `Int` and reduced it in 61 steps to 11, the smallest
value over the top of the range. The report prints the seed, and the seed
replays the run:

<!-- agl: exit 1 -->
```text title="agl test --seed 7 top"
FAIL  app.test_clamp_never_passes_the_top
      seed 7: replay with `agl test --seed 7`
      src/main_test.agl:12:5: t.check: below the value
      src/main_test.agl:10:3: t.forall: failed for 11 after 61 shrinks

1 test: 0 passed, 1 failed
```

`agl test --explore n` reruns each test under `n` further seeds, and a
failure names the seed that produced it.

## The simulated world

`t.io` is an `Io` backed by a virtual clock, an in-memory file system, a
scripted console and a seeded scheduler. The functions of `std.testing` set
that world up and read it back. They take the simulated `Io`, and may be
called only in test files.

| Function | Does |
| --- | --- |
| `testing.stdin(io, lines)` | Scripts the lines `read_line` returns |
| `testing.stdin_failure(io, reason)` | Makes the next `read_line` after the lines queued so far give `Err(Failed(reason))` |
| `testing.printed(io)` | The lines printed so far |
| `testing.file(io, path, content: text)` | Puts a file in the in-memory file system |
| `testing.advance(io, span)` | Moves the virtual clock forward |
| `testing.log_lines(io)` | The lines logged so far |

```rust title="AGL"
module app

import std.fs
import std.stream
import std.time

pub fn ask_name(console: Console) -> Result<String, stream.Error | Cancelled> {
  console.print("name?")?
  return Ok(console.read_line()?.or("nobody"))
}

pub fn retry_after(io: Io, path: String) -> Result<String, fs.Error | Cancelled> {
  io.log.warn("waiting for the file")
  io.clock.sleep(time.minutes(5))?
  return io.fs.read_string(path)
}
```

<!-- agl: file src/main_test.agl -->
```rust title="AGL"
module app

import std.fs
import std.stream
import std.testing
import std.time

fn test_ask_name_reads_one_line(t: Test) -> Result<(), stream.Error | Cancelled> {
  testing.stdin(t.io, ["Ada"])
  t.equal(ask_name(t.io.console)?, want: "Ada")
  t.equal(testing.printed(t.io), want: ["name?"])
  return Ok(())
}

fn test_retry_waits_five_minutes(t: Test) -> Result<(), fs.Error | Cancelled> {
  testing.file(t.io, "report.txt", content: "ready")
  t.equal(retry_after(t.io, "report.txt")?, want: "ready")
  t.equal(t.io.elapsed(), want: time.minutes(5))
  t.equal(testing.log_lines(t.io).len(), want: 1)
  return Ok(())
}
```

```text title="agl test"
ok    app.test_ask_name_reads_one_line
ok    app.test_retry_waits_five_minutes

2 tests: 2 passed, 0 failed
```

The second test sleeps for five minutes of virtual time and returns at once:
the clock moves on its own only when no task is ready, and then jumps to the
earliest timer. A path no test created is `NotFound`.
[Concurrency](concurrency.md) shows the seeded scheduler and the deadlock
report.

## Other places a test lives

| Form | Lives in | Sees | Runs with |
| --- | --- | --- | --- |
| `fn test_name(t: Test)` | `src/…/<name>_test.agl`, beside the module's files | The module's private items | The simulated `Io` |
| A fenced example in a `///` comment | On the item it documents | The module's private items | The simulated `Io` |
| A contract test | Generated from each `ensures` clause; no source | | No `Io`: the function is pure |
| A specification test | `spec/*.spec.agl` at the package root | Only `pub` items, through `import` | The simulated `Io` |
| An integration test | `spec/*.integration.agl` | Only `pub` items | The real `Io`, under `agl test --integration` |

A fenced example in a doc comment is compiled as the body of a test function
with `t: Test` in scope:

```rust title="AGL"
module app

/// Doubles a number.
///
/// ```
/// t.equal(double(2), want: 4)
/// ```
pub fn double(n: Int) -> Int {
  n * 2
}
```

```text title="agl test"
ok    app.double.example_1

1 test: 1 passed, 0 failed
```

<!-- agl: save double -->

A file under `spec/` is a module of its own, named `app.spec` in a package
named `app`. `spec/clamp.spec.agl` joins the package of [the form](#the-form). It imports the modules it tests, so it can use only what they
mark `pub`: a specification test states behaviour that callers rely on.

<!-- agl: restore form -->
<!-- agl: file spec/clamp.spec.agl -->
```rust title="AGL"
module app.spec

import app

fn test_clamp_is_part_of_the_interface(t: Test) {
  t.equal(app.clamp(5, low: 0, high: 10), want: 5)
}
```

```text title="agl test app.spec"
ok    app.spec.test_clamp_is_part_of_the_interface

1 test: 1 passed, 0 failed
```

The filter `app.spec` leaves out the two tests of `src/main_test.agl`, which
a plain `agl test` also runs.

Contract tests are described under
[Contracts and refinements](contracts.md).

## Benches

A bench is a named block that states its limits in a `@budget` attribute on
the line above. It lives in a file under `spec/`, so that the limits are owned
by a person and not by the code they measure. `agl check` checks the bench;
nothing runs it yet.

`@noalloc` on a function states the same kind of promise in the source: the
function does not allocate. This package has both, in `src/main.agl` and
`spec/perf.spec.agl`:

```rust title="AGL"
module app

@noalloc
pub fn sum_below(n: Int) -> Int {
  var total = 0
  for i in 0..<n {
    total = total + i
  }
  return total
}
```

<!-- agl: file spec/perf.spec.agl -->
```rust title="AGL"
module app.spec

import std.time
import app

@budget(time: time.ms(5), allocs: 0)
bench "sum below" {
  let _ = app.sum_below(1000)
}
```

`agl check` prints nothing and exits with status 0. `agl test` reports
`0 tests: 0 passed, 0 failed`: a bench is not a test.

`@budget` takes one or more of `time:` (a `time.Duration`), `allocs:`,
`bytes:` and `copied:` (each an `Int`), each once. A bench must have one:

<!-- agl: file spec/perf.spec.agl -->
```rust title="AGL, rejected"
module app.spec

import app

bench "sum below" {
  let _ = app.sum_below(1000)
}
```

```text title="agl check"
spec/perf.spec.agl:5:7-5:18: error[call-attribute-arguments-mismatch] a bench must have a `@budget` with its limits, as in `@budget(time: time.ms(5))`, on the line above
  docs: agl explain call-attribute-arguments-mismatch
```

A value of the wrong type, such as `@budget(time: 5)`, is the same
diagnostic. A bench in a file outside `spec/` is `test-bench-misplaced`. The
earlier spelling, `bench "sum below" budget(allocs: 0) { }`, is
`syntax-attribute-spelling-stale`, and its `safe` fix writes `@budget(allocs: 0)`
above the bench. [Functions](functions.md#retiring-a-function) covers the
attribute rules and `@deprecated`.

## `agl test`

`agl test` checks the package first. A package with diagnostics runs no
tests. Every flag, the exit statuses and the JSON output are on
[`agl test`](../toolchain/test.md).

| Command | Does |
| --- | --- |
| `agl test` | Runs every test of the package in the current directory |
| `agl test word` | Runs only the tests whose qualified name contains `word` |
| `agl test --seed n` | Seeds each test's generators, scheduler and `Rand` with `n` |
| `agl test --explore n` | Reruns each test under `n` further seeds |
| `agl test --integration` | Also runs the tests of `spec/*.integration.agl` files |
| `agl --json test` | Prints one JSON object per test, then a summary object |

On the first program on this page:

<!-- agl: restore form -->
```text title="agl --json test"
{"failures":[],"passed":true,"seed":0,"test":"app.test_clamp_keeps_values_in_range"}
{"failures":[],"passed":true,"seed":0,"test":"app.test_clamp_never_passes_the_top"}
{"summary":{"failed":0,"passed":2,"tests":2}}
```

The exit status is 0 when every test passed, 1 when a test failed or the
package has diagnostics, and 2 for a usage or internal error.

## What the compiler rejects

### A function in a test file that nothing calls

<!-- agl: restore double -->
<!-- agl: file src/main_test.agl -->
```rust title="AGL, rejected"
module app

fn double_is_even(t: Test) {
  t.equal(double(3) % 2, want: 0)
}
```

```text title="agl check"
src/main_test.agl:3:4-3:18: error[test-helper-unused] `double_is_even` is a helper that nothing calls; a test's name starts with `test_`, as in `test_double_is_even`
  fix (review): rename to `test_double_is_even`
    3:4-3:18 -> "test_double_is_even"
  docs: agl explain test-helper-unused
```

A function in a test file without the `test_` prefix is a helper. A helper
that nothing calls is a test that would never run, so the fix offers the
prefix. It is a `review` fix: apply it with `agl fix --review`, or delete the
function.

### A `test_` function with another signature

<!-- agl: restore double -->
<!-- agl: file src/main_test.agl -->
```rust title="AGL, rejected"
module app

fn test_double(t: Test, n: Int) {
  t.equal(double(n), want: n + n)
}
```

```text title="agl check"
src/main_test.agl:3:4-3:15: error[test-signature-invalid] `test_double` is named as a test, but a test's only parameter is a plain `t: Test`; a test is `fn test_double(t: Test)`, and a helper's name does not start with `test_`
  docs: agl explain test-signature-invalid
```

A test takes one `Test` and nothing else. For a table of inputs, loop inside
the test, or use `t.forall`.

### `Test` outside a test file

```rust title="AGL, rejected"
module app

pub fn double(n: Int) -> Int {
  n * 2
}

fn test_double(t: Test) {
  t.equal(double(2), want: 4)
}
```

```text title="agl check"
src/main.agl:7:19-7:23: error[test-type-forbidden] `Test` exists only in test files: a test, or a helper that checks something, belongs in a `_test.agl` file beside this one
  docs: agl explain test-type-forbidden
```

Move the function to `src/main_test.agl`. `Test` is a capability, so a helper
that checks anything takes `t` as a parameter, and lives in a test file too.

### A test written another language's way

<!-- agl: restore double -->
<!-- agl: file src/main_test.agl -->
```rust title="AGL, rejected"
module app

#[test]
fn test_double() {
  assert_eq!(double(2), 4)
}
```

```text title="agl check"
src/main_test.agl:3:1-3:8: error[foreign-test-form] a test is a function, `fn test_name(t: Test)`, in a `_test.agl` file beside the module's files; check with `t.equal(got, want: w)`
  docs: agl explain foreign-test-form
src/main_test.agl:5:3-5:12: error[foreign-test-form] a test is a function, `fn test_name(t: Test)`, in a `_test.agl` file beside the module's files; check with `t.equal(got, want: w)`
  docs: agl explain foreign-test-form
```

Write `fn test_double(t: Test)` and `t.equal(double(2), want: 4)`.

## Coming from another language

| Language | A test is | Equality check | Time and I/O in a test |
| --- | --- | --- | --- |
| AGL | `fn test_name(t: Test)` in `name_test.agl` | `t.equal(got, want: w)` | Simulated: `t.io` |
| Go | `func TestName(t *testing.T)` in `name_test.go` | `if got != want { t.Errorf(…) }` | Real, unless the code takes interfaces and the test passes fakes; `testing/synctest` (Go 1.25) fakes time |
| Rust | `#[test] fn name()` in a `mod tests` or under `tests/` | `assert_eq!(got, want)` | Real, unless the code is generic over traits and the test passes fakes |
| Python | `def test_name():` under pytest | `assert got == want` | Real, unless patched with `unittest.mock` |

The file suffix and the `t` parameter follow Go. Two habits differ. A Go test
stops a function at the first `t.Fatal`, and a Rust test at the first failed
`assert_eq!`; `t.equal` reports and continues, and `t.fail` is the call that
stops. And a fake is never written by hand or patched in: the code under test
receives `t.io` where it would receive the real `Io`.

## Not built yet

- `t.system()` is checked and cannot be called: an integration test fails
  with `not built yet in the bootstrap interpreter`.
- The test cache is not built: `agl test` runs every test each time.
  `agl test --all` and `agl test --copies` exit with status 2.
- `agl bench` is not built yet, and is not in the binary. A bench and its
  `@budget` are checked and never measured.

## Look it up

- `agl explain test-signature-invalid`, `test-helper-unused`,
  `test-type-forbidden` and `foreign-test-form` print each rule shown above.
  The rest of the area: `test-call-forbidden`, `test-item-use-forbidden`,
  `test-module-import-forbidden`, `test-shipped-impl-forbidden`,
  `test-method-prefix-forbidden`, `test-simulation-forbidden`,
  `test-system-io-forbidden`, `test-integration-item-forbidden`,
  `test-bench-misplaced` and `test-inputs-unsatisfiable`.
  A bench's `@budget` is checked by
  [`call-attribute-arguments-mismatch`](../toolchain/diagnostics/call.md#call-attribute-arguments-mismatch) and
  [`syntax-attribute-spelling-stale`](../toolchain/diagnostics/syntax.md#syntax-attribute-spelling-stale).
  [`test` diagnostics](../toolchain/diagnostics/test.md) lists them all.
- The [specification](https://claude.ai/artifact/TJxeMXqixYmDNkVNbEWp76),
  section 12, defines the test forms and the methods of `Test`. Section 13
  lists `std.testing`, and section 11 the simulated scheduler.
- [Capabilities](capabilities.md) explains why code under test takes its
  `Io` as a parameter.
- Tour lesson: [Tests](../tour/09-tests.md).
