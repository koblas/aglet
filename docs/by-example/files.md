# Files

Files are reached through `Fs`, the capability at `io.fs`. A function
that takes no `Fs` cannot read or write a file.

```rust title="AGL"
module app

import std.fs

// A function that touches files takes an `Fs`. `fs.Error` says how a call
// failed: `NotFound`, `Denied`, `Exists` or `Failed`.
fn first_line(files: Fs, path: String) -> Result<String, fs.Error | Cancelled> {
  match files.read_string(path) {
    Ok(text) => Ok(text.lines().first().or("")),
    Err(fs.NotFound(_)) => Ok(f"{path} is not there"),
    Err(e) => Err(e),
  }
}

pub fn main(io: Io, args: List<String>) -> Result<(), fs.Error | Cancelled> {
  // `io.fs` reaches the directory the program runs in. `dir` narrows it:
  // `notes` sees only what is under `notes/`.
  match io.fs.make_dir("notes") {
    Ok(_) => {},
    // A second run finds the directory already made.
    Err(fs.Exists(_)) => {},
    Err(e) => return Err(e),
  }
  let notes = io.fs.dir("notes")

  // Write a whole file, then read it back.
  notes.write_string("today.txt", content: "buy tea\nwater the fern\n")?
  io.console.print(first_line(notes, "today.txt")?)?
  io.console.print(first_line(notes, "tomorrow.txt")?)?

  // `list` gives one `fs.Entry` per file: `name`, `size`, `is_dir`.
  for entry in notes.list(".")? {
    io.console.print(f"{entry.name}: {entry.size} bytes")?
  }

  // A path that leaves the narrowed directory is refused.
  match notes.read_string("../agl.toml") {
    Err(fs.Denied(path)) => io.console.print(f"{path} is out of reach")?,
    Err(e) => return Err(e),
    Ok(_) => io.console.print("read it")?,
  }
  return Ok(())
}
```

```text title="agl run"
buy tea
tomorrow.txt is not there
today.txt: 23 bytes
../agl.toml is out of reach
```

## Notes

- Every `Fs` call returns a `Result` whose error is
  `fs.Error | Cancelled`. `import std.fs` is needed to name the error and
  its variants.
- `read_only` gives an `FsRead`, which has no call that writes, and
  `add_only` an `FsAdd`, which creates files and never replaces one. `dir`
  keeps the type and limits it to a directory: a path outside it returns
  `Denied`.
- `read_string` and `write_string` move a whole file at once.
  `write_string` replaces a file that is already there.
- Under `agl test` the `Fs` is simulated and starts empty.
  `testing.file(t.io, path, content: text)` puts a file in it, so a test
  never touches the real disk.
- In Go `os.ReadFile` and `os.WriteFile` are callable from any function,
  and each returns an `error` to compare with `os.ErrNotExist`. AGL passes
  the `Fs` in, and the ways a call can fail are the variants of
  `fs.Error`, read with `match`.

More: [Capabilities](../language/capabilities.md).

Next: [Logging](logging.md)
