# `agl build`

`agl build` checks a package as `agl run` does, then compiles `main` and the
functions it calls to one native executable through LLVM. The executable prints,
traps and exits as `agl run` does on the same package. Only part of the language
compiles yet; a program that uses the rest is refused before anything is written.

## Synopsis

```text
agl build [--json] [--release] [-o <path>]
```

## Example

```rust title="AGL"
module app

fn sum_below(limit: Int) -> Int {
  var total = 0
  var n = 0
  while n < limit {
    total = total + n
    n = n + 1
  }
  return total
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(f"sum below 10: {sum_below(10 + args.len())}")?
  return Ok(())
}
```

<!-- agl: exit 0 -->
```text title="agl build"
```

`agl build` prints nothing when it succeeds. It writes the executable to
`target/app`, named after the package in `agl.toml`:

```text title="./target/app"
sum below 10: 45
```

A trap ends the executable as it ends `agl run`: the trap report on standard
error, then exit status 101.

```rust title="AGL"
module app

fn double(n: Int8) -> Int8 {
  n * 2
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let n: Int8 = Int8.truncate(args.len() + 100)
  io.console.print(f"{double(n)}")?
  return Ok(())
}
```

<!-- agl: exit 0 -->
```text title="agl build"
```

```text title="./target/app"
src/main.agl:4:3: trap Overflow: the result does not fit `Int8`
  src/main.agl:4:3
  src/main.agl:9:23
  src/main.agl:7:1
```

## What compiles

| Compiles | Refused for now |
| --- | --- |
| `Int` and the sized integer types, with every overflow, division and shift check | Tasks, channels and `select` |
| `Bool`, `()`, records, tuples, sums, recursive sums and error unions | Capabilities other than `io.console.print` |
| `match`, `if`, `while`, `for` over an integer range, `break`, `continue`, `return` | Resources and `defer` |
| Generic functions and types, one copy per set of type arguments | Lists (but `args.len()`), maps, closures, `Float` |
| `requires` and `ensures`, `?` and the return trace | `--release` |
| `io.console.print`, string literals, `f` strings | Foreign functions |

A refused program stops the build with one line naming what does not compile:

```rust title="AGL"
module app

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let names = ["ada", "grace"]
  io.console.print(f"{names.len()} names")?
  return Ok(())
}
```

<!-- agl: exit 2 -->
```text title="agl build"
agl: src/main.agl:3:1: a list is not compiled yet
```

`agl run` runs such a program in the interpreter.

## Arguments and flags

| Argument or flag | Does |
| --- | --- |
| `-o <path>`, `--output <path>` | Writes the executable to `<path>` instead of `target/<package name>` |
| `--release` | Not built yet: stops with status 2 |
| `--json` | Prints the diagnostics of a package that does not check as JSON |

<!-- agl: exit 2 -->
```text title="agl build --release"
agl: `agl build --release` is not compiled yet (#636)
```

`agl build` runs `clang` to compile and link. Set `AGL_CLANG` to use another
one.

## Exit status

| Status | When |
| --- | --- |
| 0 | The executable was written |
| 1 | The package has diagnostics |
| 2 | No `pub fn main`, something that does not compile yet, `--release`, or `clang` failed |

The executable itself exits 0 when `main` returns `Ok`, 1 when it returns
`Err` and 101 on a trap. A trap `StackOverflow` comes at the package's `calls`
limit, as in `agl run`. If the native stack runs out first, the executable
prints `agl: stack overflow: the program ran out of native stack` and exits
101.

## Not built yet

- `--release`, and its check that no `todo` is left.
- Tasks, capabilities other than the console, resources and collections.
- A program is not yet one static file: on Linux it links against the C library.

## See also

- [`agl run`](run.md) runs `main` in the interpreter.
- [`agl check`](check.md) is the whole of what aglet verifies before a build.
- [Status](../status.md): what is built and in what order.
