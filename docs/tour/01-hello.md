# Hello, world

An AGL program is a package: a directory that holds an `agl.toml` file and
`.agl` files under `src/`. You make a directory named `app` and put two files
in it. The first is `agl.toml`:

```toml title="agl.toml"
[package]
name = "app"
version = "0.1.0"
edition = "2027"
```

The second is `src/main.agl`. Every file starts with `module` and the package
name. The program starts at `main`, which receives `io`, the only way to reach
the world outside the program, and the command-line arguments. Printing can
fail, so `print` returns a `Result`: the `?` after the call passes a failure
up to the caller, and `main` ends by returning `Ok(())`.

```rust title="AGL"
module app

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print("hello, world")?
  return Ok(())
}
```

You run `agl run` from the `app` directory. It checks the package, then runs
`main`.

```text title="agl run"
hello, world
```

## Change it

Replace line 4 with `print("hello, world")`, the form most other languages
use, and run `agl check`:

<!-- agl: replace src/main.agl:4 `io.console.print("hello, world")?` with `print("hello, world")` -->
<!-- agl: exit 1 -->
```text title="agl check"
src/main.agl:4:3-4:8: error[foreign-print-call] printing goes through a capability: `io.console.print(…)` or `io.log.info(…)`
  docs: agl explain foreign-print-call
```

AGL has no global `print`: you put `io.console.print("hello, world")?` back.
`agl check` prints nothing when the package is clean.

The full rules are in [Modules and packages](../language/modules.md).

Next: [Values](02-values.md)
