# Logging

A program logs through `Log`, the capability at `io.log`. Each call writes
one line to standard error, with a level, a message and any fields.

```rust title="AGL"
module app

// A function that logs takes a `Log`. A log call returns nothing: it
// cannot fail and cannot be cancelled, so it takes no `?`.
fn serve(log: Log, port: Int) {
  // Four levels, lowest first.
  log.debug("reading the configuration")
  log.info("server started")
  // The `_with` forms add fields: pairs of a name and a `String` value.
  log.info_with("listening", fields: [("port", f"{port}")])
  log.warn_with("disk is filling", fields: [("mount", "/var"), ("free_mb", "120")])
  log.error("giving up")
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  // `io.log` is the `Log` part of `Io`. It writes one JSON object per
  // line to standard error, so the log never mixes with what the
  // program prints on standard output.
  serve(io.log, 8080)
  return Ok(())
}
```

```text title="agl run"
{"level":"debug","message":"reading the configuration"}
{"level":"info","message":"server started"}
{"level":"info","message":"listening","port":"8080"}
{"level":"warn","message":"disk is filling","mount":"/var","free_mb":"120"}
{"level":"error","message":"giving up"}
```

## Notes

- The levels are `debug`, `info`, `warn` and `error`. Each has a `_with`
  form that takes `fields`, a list of `(String, String)` pairs.
- A field value is a `String`. A number goes through an f-string first, as
  `port` does.
- Log lines go to standard error. `agl run 2>/dev/null` hides them, and
  what the program prints with `io.console` is not affected.
- In a test, `testing.log_lines(t.io)` gives the lines logged so far.
- In Go `log.Println` and `slog.Info("listening", "port", 8080)` write
  through a global default logger that any function can reach, and the
  output format is set by a handler. In AGL the `Log` is passed in, and a
  struct that keeps its own logger becomes a function that takes one.

More: [Capabilities](../language/capabilities.md).

Next: [Exit status](exit-status.md)
