# Command-line arguments

The arguments of a program arrive as `args`, the second parameter of
`main`. They are a `List<String>`, in the order given.

```rust title="AGL"
module app

// The arguments arrive as the second parameter of `main`. There is no
// global to read them from, and the program's own name is not among them.
pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(f"{args.len()} arguments")?

  // `get` returns an `Option`: an argument that was not given is `None`.
  let heading = args.get(0).or("south")
  // An argument is a `String`. `Int.parse` returns `None` for text that
  // is not a number, and `and_then` skips it when the argument is absent.
  let steps = args.get(1)
    .and_then(fn(text) { Int.parse(text) })
    .or(1)
  io.console.print(f"go {heading}, {steps} steps")?

  // The whole list, in order.
  for (position, arg) in args.enumerate() {
    io.console.print(f"{position}: {arg}")?
  }
  return Ok(())
}
```

`agl run` passes everything after `--` to the program:

```text title="agl run -- north 3"
2 arguments
go north, 3 steps
0: north
1: 3
```

With no arguments the list is empty, and the fallbacks apply:

```text title="agl run"
0 arguments
go south, 1 steps
```

## Notes

- The `--` is required. `agl run north 3` is a usage error from `agl`
  itself, with exit status 2.
- Everything after `--` reaches the program untouched, flags included:
  `agl run -- --json` gives `main` the argument `--json`.
- `args[0]` is not AGL (`foreign-bracket-index`). `args.get(0)` returns an
  `Option`, so a missing argument is handled where it is read and cannot
  trap.
- A function other than `main` sees the arguments only when `main` passes
  them to it.
- In Go `os.Args` is a global slice that any function can read, and
  `os.Args[0]` is the program's name. AGL's `args` starts at the first
  real argument, and `os.Args[3]` on a short list panics where
  `args.get(3)` is `None`.

More: [`agl run`](../toolchain/run.md).

Next: [Line filters](line-filters.md)
