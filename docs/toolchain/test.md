# `agl test`

`agl test` checks the package in the current directory, then runs its tests in
the interpreter: every `test_` function of a `_test.agl` or `spec/*.spec.agl`
file, every example in a doc comment, every contract and every law. Each test
gets a simulated world of its own, so a run reads no clock, file or network
and gives the same result on every machine. It writes nothing.

How a test is written is on [Tests](../language/tests.md). This page is the
command.

## Synopsis

```text
agl test [--json] [--seed <N>] [--explore <N>] [--integration] [FILTER]
```

## A run

`src/main.agl` and `src/main_test.agl` of a package named `app`:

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

<!-- agl: file src/main_test.agl -->
```rust title="AGL"
module app

fn test_clamp_keeps_values_in_range(t: Test) {
  t.equal(clamp(5, low: 0, high: 10), want: 5)
  t.equal(clamp(-3, low: 0, high: 10), want: 0)
}

fn test_clamp_never_passes_the_top(t: Test) {
  t.forall<Int>(fn(each, n) {
    let c = clamp(n, low: 0, high: 10)
    each.check(that: c <= 10, reason: "above the top")
  })
}
```

<!-- agl: exit 0 -->
```text title="agl test"
ok    app.test_clamp_keeps_values_in_range
ok    app.test_clamp_never_passes_the_top

2 tests: 2 passed, 0 failed
```

<!-- agl: save passing -->

Each test prints one line as it ends: `ok` or `FAIL`, then its qualified name,
which is the module and the function. The last line counts them. Tests run in
a fixed order, and every test runs on every invocation: the test cache is not
built yet.

## A failing test

With the comparison on line 6 of `src/main.agl` changed to `n > high * 2`,
`clamp` lets 11 to 20 through:

<!-- agl: replace src/main.agl:6 `n > high` with `n > high * 2` -->
<!-- agl: exit 1 -->
```text title="agl test"
ok    app.test_clamp_keeps_values_in_range
FAIL  app.test_clamp_never_passes_the_top
      seed 0: replay with `agl test --seed 0`
      src/main_test.agl:11:5: t.check: above the top
      src/main_test.agl:9:3: t.forall: failed for 11 after 0 shrinks

2 tests: 1 passed, 1 failed
```

<!-- agl: save failing -->

A failure prints the place of each failed check under the test's line. A
failed test does not stop the run: a test is an isolation boundary, so a trap
ends that test alone. The `seed` line is printed when a generated value
failed, or when the run used a seed other than 0.

## A package that does not check

A package with a diagnostic prints its diagnostics, as
[`agl check`](check.md) does, and runs no test. The exception is the `format`
area: `agl test` reads a file in any layout and never prints a `format`
diagnostic.

<!-- agl: restore passing -->
<!-- agl: replace src/main_test.agl:5 `want: 0` with `want: "zero"` -->
<!-- agl: exit 1 -->
```text title="agl test"
src/main_test.agl:5:46-5:52: error[type-value-mismatch] expected `Int`, found `String`
  docs: agl explain type-value-mismatch
```

## Arguments and flags

| Argument or flag | Does |
| --- | --- |
| `FILTER` | Runs only the tests whose qualified name contains this text. A filter that matches nothing runs 0 tests and exits with status 0 |
| `--seed <N>` | Seeds each test's simulated world with `N`: its generators, its scheduler and its `Rand`. Default 0. `N` is an unsigned 64-bit integer |
| `--explore <N>` | Reruns each test under `N` further seeds after the base seed. A failure reports the first seed that failed |
| `--integration` | Also runs the tests of `spec/*.integration.agl` files |
| `--all` | Not built yet: exits with status 2 |
| `--copies` | Not built yet: exits with status 2 |
| `--json` | Prints one object per test, then a summary object: [JSON output](json.md#test-result) |

### `FILTER`

The filter is a substring of the qualified name, not a pattern:

<!-- agl: restore failing -->
<!-- agl: exit 0 -->
```text title="agl test keeps"
ok    app.test_clamp_keeps_values_in_range

1 test: 1 passed, 0 failed
```

A module name is part of the qualified name, so `agl test app.spec` runs the
tests of the `spec/` files alone.

### `--seed`

A seed replays a run. The failing value and the number of shrinks depend on
the seed, and the same seed of the same program gives the same report every time:

<!-- agl: exit 1 -->
```text title="agl test --seed 7 top"
FAIL  app.test_clamp_never_passes_the_top
      seed 7: replay with `agl test --seed 7`
      src/main_test.agl:11:5: t.check: above the top
      src/main_test.agl:9:3: t.forall: failed for 11 after 0 shrinks

1 test: 0 passed, 1 failed
```

### `--explore`

`agl test --explore 3` runs each test under the base seed and then under 3
further seeds. A test that waits on tasks can pass under one schedule and fail
under another; exploring seeds is how such a failure is found, and the seed in
the report replays it. [Concurrency](../language/concurrency.md) shows a test
that fails under one seed of four.

<!-- agl: restore passing -->
<!-- agl: exit 0 -->
```text title="agl test --explore 3"
ok    app.test_clamp_keeps_values_in_range
ok    app.test_clamp_never_passes_the_top

2 tests: 2 passed, 0 failed
```

A test is printed once, however many seeds it ran under.

### `--integration`

A file `spec/*.integration.agl` holds tests that are left out of a plain
`agl test`. `spec/smoke.integration.agl`:

<!-- agl: file spec/smoke.integration.agl -->
```rust title="AGL"
module app.spec

import app

fn test_clamp_from_outside(t: Test) {
  t.equal(app.clamp(50, low: 0, high: 10), want: 10)
}
```

<!-- agl: exit 0 -->
```text title="agl test --integration"
ok    app.spec.test_clamp_from_outside
ok    app.test_clamp_keeps_values_in_range
ok    app.test_clamp_never_passes_the_top

3 tests: 3 passed, 0 failed
```

## Exit status

| Status | When |
| --- | --- |
| 0 | Every test that ran passed, including a run of 0 tests |
| 1 | A test failed, or the package has a diagnostic and no test ran |
| 2 | The current directory is not a package, a flag is not built yet or not valid, or a test met an internal error of the toolchain |

## With `--json`

One object per test, in the order the tests end, then one summary object. The
failing package, with the filter `top`:

<!-- agl: restore failing -->
<!-- agl: exit 1 -->
```text title="agl --json test top"
{"failures":[{"kind":"check","lines":[],"message":"t.check: above the top","return_trace":[],"return_trace_dropped":0,"span":{"file":"src/main_test.agl","start":{"col":5,"line":11}},"trap":null},{"kind":"check","lines":[],"message":"t.forall: failed for 11 after 0 shrinks","return_trace":[],"return_trace_dropped":0,"span":{"file":"src/main_test.agl","start":{"col":3,"line":9}},"trap":null}],"passed":false,"seed":0,"test":"app.test_clamp_never_passes_the_top"}
{"summary":{"failed":1,"passed":0,"tests":1}}
```

A test object has `test` (the qualified name), `passed`, `seed` (the seed of
the run reported) and `failures`. Each failure has a `kind`, a `message`, the
`span` of the check, further `lines` of detail and the `return_trace` of an
error that travelled through `?`. The fields and the failure kinds are listed
under [JSON output](json.md#test-result). A package that does not check prints
diagnostic objects and no summary.

## Limits

A test may take 1,000,000,000 evaluation steps across all its tasks, hold
512 MiB of heap and nest 50,000 calls. Past a limit the test fails alone and
the run goes on: [Limits](index.md#limits).

## Not built yet

- The test cache. The specification has `agl test` run the tests whose cache
  key changed; `agl test` runs every test each time.
- `--all` and `--copies` are in the binary and do nothing else:

<!-- agl: exit 2 -->
```text title="agl test --all"
agl: `agl test` takes no --all or --copies yet in the bootstrap compiler
```

- `t.system()`, the real `Io` of an integration test, is checked and cannot be
  called: a test that calls it fails with
  `not built yet in the bootstrap interpreter`.
- `agl bench` and `agl mutate` are not in the binary.

## See also

- [Tests](../language/tests.md): test files, `t.equal`, `t.forall`, the
  simulated world.
- [Contracts and refinements](../language/contracts.md): the contract tests
  `agl test` runs.
- [`agl run`](run.md) runs `main` with the real `Io`.
- [`test` diagnostics](diagnostics/test.md).
- The specification, sections [12](../spec/12-contracts-refinements-and-tests.md) and [14](../spec/14-toolchain.md).
