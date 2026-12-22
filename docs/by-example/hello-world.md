# Hello world

The first program prints one line. It shows the three things every AGL
program has: a `module` line, a `main` function, and `io`.

```rust title="AGL"
module app

// `main` is where the program starts. It receives `io`, the only way to
// reach the world outside the program, and the command-line arguments.
pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  // Printing can fail, so `print` returns a `Result`. The `?` passes a
  // failure up to the caller.
  io.console.print("hello world")?
  return Ok(())
}
```

A program is a package: a directory with an `agl.toml` file and this file
at `src/main.agl`. `agl run` checks the package, then runs `main`.

```text title="agl run"
hello world
```

## Notes

- There is no global `print`. A function prints only when it is handed
  `io`, or the `Console` inside it, as a parameter. A function that takes
  neither cannot print. [Capabilities](capabilities.md) shows this.
- `main` has one signature. Any other is `type-main-signature-invalid`.
- In Go this program is `fmt.Println("hello world")` inside `func main()`.
  Go's `main` can reach the console, the file system and the network from
  anywhere; AGL's `main` passes them down.

More: [Hello, world](../tour/01-hello.md) in the tour sets up `agl.toml`.

Next: [Values](values.md)
