# Toolchain

One binary, `agl`, holds every tool, and every command can answer in JSON
([the specification, section 14](https://claude.ai/artifact/TJxeMXqixYmDNkVNbEWp76)). The tools are part of the language:
an implementation without them does not conform. There is no separate
formatter, test runner, language server or build tool to install or to keep in
step. Each command has a page with its arguments, its exit statuses and its
JSON output.

## Commands

| Command | Does | Built |
| --- | --- | --- |
| [`agl check`](check.md) | Parses and checks a package or a file, and prints every diagnostic, one per root cause | Yes |
| [`agl fix`](fix.md) | Applies the `safe` fixes of a package; with `--review`, the `review` fixes too | Yes |
| [`agl fmt`](fmt.md) | Rewrites files into the canonical layout | Yes |
| [`agl test`](test.md) | Checks a package, then runs its tests in a simulated world | Yes, without the test cache: `--all` and `--copies` are not built yet |
| [`agl run`](run.md) | Checks a package, then runs `main` in the interpreter with the real `Io` | Yes, for the console and the clock |
| [`agl build`](build.md) | Compiles a package to native code | Integers, records, sums, `match`, loops and the console; the rest is not built yet |
| [`agl api`](api.md) | Writes the `api.agli` interface files, verifies them, or labels the change since a git revision | Yes |
| [`agl query`](query.md) | Answers a question about a package from the checked code | Yes, for ten questions |
| [`agl oracle-diff`](oracle-diff.md) | Lists the protected files changed and the safeguards loosened since a git revision | Yes, without the changes of access |
| [`agl explain`](explain.md) | Prints the rule, an example and the fix for one diagnostic, or one topic of the language | Yes |
| [`agl guide`](guide.md) | Prints the core of the language, sized for a model's context, and lists the topics | Yes |
| [`agl lex`, `agl parse`](lex-parse.md) | Print the token stream and the syntax tree of one file. Aids of the bootstrap compiler, not in the specification | Yes |

`--json` is a global flag: it goes before or after the command, and makes the
command print one JSON object per line. [JSON output](json.md) lists every
object. `agl --help` and `agl <command> --help` print the usage, and
`agl --version` the version.

The specification also defines `agl lock`, `agl refactor`,
`agl mutate` and `agl bench`. They are not built yet, and not in the binary:
`agl` reports an unrecognised subcommand and exits with status 2.

## The loop

`check`, `fix`, `test`, `run`: four commands, run from the package directory.
A package named `app`, with `src/main.agl`:

```rust title="AGL, rejected"
module app

import std.string

pub fn total(prices: List<Int>) -> Int {
  var sum = 0
  for price in prices {
    sum = sum + price
  }
  return sum
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let scale = 100
  return io.console.print(f"total: {total([120, 80, 45])}")
}
```

and `src/main_test.agl`:

<!-- agl: file src/main_test.agl -->
```rust title="AGL"
module app

fn test_total_adds_every_price(t: Test) {
  t.equal(total([1, 2, 3]), want: 6)
}
```

[`agl check`](check.md) prints what is wrong, and for each diagnostic whether
a fix is known:

<!-- agl: exit 1 -->
```text title="agl check"
src/main.agl:3:1-3:18: error[import-name-unused] `import std.string` is never used
  fix (safe): remove the import
    3:1-5:1 -> ""
  docs: agl explain import-name-unused
src/main.agl:14:7-14:12: error[name-binding-unused] `scale` is never used
  fix (safe): replace with `_`
    14:7-14:12 -> "_"
  docs: agl explain name-binding-unused
```

[`agl fix`](fix.md) applies the `safe` fixes and prints what remains, here
nothing:

<!-- agl: exit 0 -->
```text title="agl fix"
fixed src/main.agl
```

[`agl test`](test.md) runs the tests:

<!-- agl: exit 0 -->
```text title="agl test"
ok    app.test_total_adds_every_price

1 test: 1 passed, 0 failed
```

[`agl run`](run.md) runs `main`:

<!-- agl: exit 0 -->
```text title="agl run"
total: 245
```

A diagnostic with no `safe` fix is repaired by hand, with
[`agl explain`](explain.md) for the rule, and the loop starts again at
`agl check`. `agl test` and `agl run` check the package themselves, so a run
never executes code that does not check. [`agl fmt`](fmt.md) is needed only
when layout is the one thing to change: `agl fix` repairs layout too.

## Exit status

Every command uses the same three statuses
([the specification, section 14](https://claude.ai/artifact/TJxeMXqixYmDNkVNbEWp76)):

| Status | Meaning |
| --- | --- |
| 0 | Clean: nothing to report, or the answer was printed |
| 1 | Diagnostics or failures were reported |
| 2 | A usage or internal error, or something that is not built yet |

`agl run` exits with the program's status: 0 when `main` returns `Ok`, 1 when
it returns `Err`, and 101 on a trap. Each command's page says when it gives
each status. Three cases to know: `agl query find` exits with status 1 when
nothing matches, `agl oracle-diff` exits with status 1 when it lists anything,
and `agl api --diff` exits with status 0 whatever label it prints.

## Limits

The interpreter that runs tests, runs `main` and evaluates constants enforces
these limits
([the specification, section 15](https://claude.ai/artifact/TJxeMXqixYmDNkVNbEWp76)). A test that passes one traps and fails alone; the run goes on. A program under
`agl run` that passes one stops with status 101.

| Limit | Value | Past it |
| --- | --- | --- |
| Call depth | 50,000 calls | Trap `StackOverflow` |
| Nesting | The interpreter's stack, 1 GiB less 64 MiB | Trap `StackOverflow` |
| Heap | 512 MiB per test, or per constant | Trap `OutOfMemory` |
| Compile-time evaluation | 100,000,000 steps per constant initialiser | Error `type-constant-unfinished` from `agl check`, not a trap |
| Test steps | 1,000,000,000 steps per test, across all its tasks | The test fails, kind `steps`; not a trap. `agl run` has no step budget |

`agl check` evaluates every constant's initialiser of a package that has no
other diagnostic. A step is one expression evaluated, or one item a sequence
yields. An initialiser that traps is `type-constant-traps`; one still running when its budget
is spent is `type-constant-unfinished`. A test has a budget of its own, counted over every task it
starts, so a test that never ends fails at the same step on every machine,
naming the task that was running. `isolate` does not catch it.

A package can lower these limits in `agl.toml`. This is a setting of aglet,
the bootstrap toolchain, not of the language; its conformance cases use it to
reach each limit without using much memory. The limits apply to `agl test`,
`agl run` and the constants of `agl check`:

```toml
[bootstrap.limits]
calls = 2000      # call depth
heap_mib = 16     # heap per test or constant, in MiB
stack_mib = 16    # interpreter stack, in MiB; never above the default
steps = 1000000   # steps per constant initialiser, and per test
```

Each value is a positive integer, and each one left out keeps its default. Any
other key in the table makes `agl.toml` unreadable (`package-manifest-invalid`).

A program built by `agl build` keeps the `calls` limit but ignores `heap_mib`:
it has no heap limit (see [`agl build`](build.md#memory)).

## Diagnostics

Every diagnostic has a name, a span and, where one is known, a fix marked
`safe` or `review`. [Diagnostics](diagnostics.md) explains how to read one and
how names are built, and lists every name by area with the text
`agl explain` prints.
