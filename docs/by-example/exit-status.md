# Exit status

A program's exit status comes from what `main` returns. `Ok` is status
0 and `Err` is status 1. There is no `exit` call.

```rust title="AGL"
module app

// The error `main` can return. `agl run` prints it through `Show`.
pub type UsageError =
  | NoCommand
  | UnknownCommand(name: String)

impl Show for UsageError {
  fn show(self) -> String {
    match self {
      NoCommand => "usage: app <start|stop>",
      UnknownCommand(name) => f"unknown command `{name}`",
    }
  }
}

fn command(args: List<String>) -> Result<String, UsageError> {
  let name = args.first().ok_or(NoCommand)?
  return match name {
    "start" => Ok("starting"),
    "stop" => Ok("stopping"),
    _ => Err(UnknownCommand(name)),
  }
}

// There is no `exit` call. The status comes from what `main` returns:
// `Ok` is status 0 and `Err` is status 1.
pub fn main(io: Io, args: List<String>) -> Result<(), UsageError | Cancelled> {
  let line = command(args)?
  io.console.print(line)?
  return Ok(())
}
```

<!-- agl: exit 0 -->
```text title="agl run -- start"
starting
```

With a command it does not know, `command` returns an `Err` and `main`
passes it up. `agl run` prints the error on standard error, then the path
it took through each `?`:

<!-- agl: exit 1 -->
```text title="agl run -- pause"
error: unknown command `pause`
  return trace:
    src/main.agl:22:10  Err(…)
    src/main.agl:29:27  ?
```

## Notes

- `agl run` has four statuses: 0 when `main` returns `Ok`, 1 when it
  returns `Err` or the package does not pass the check, 101 when the
  program traps, and 2 for a usage error or something not built yet.
- The error type of `main` needs `Show`: that is the text after
  `error:`.
- A program cannot choose another status, such as 3. Every failure that
  reaches `main` as an `Err` is status 1.
- Arguments for the program come after `--`.
- In Go a program calls `os.Exit(3)` from any function, with any status,
  and deferred calls do not run. In AGL the only way out is to return
  from `main`, so every function on the way up sees the error and every
  resource is released.

More: [`agl run`](../toolchain/run.md).

Next: [Modules](modules.md)
