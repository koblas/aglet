# Values and resources

Every plain value behaves as its own copy, and storage is reference counted
with no tracing collector. A `resource type` owns something outside the heap,
such as an open file: its values are linear, so each one is finished, given
away or lent, and never copied. A resource left unfinished releases itself.

## The problem

A Go function that opens a file and returns early on an error leaks the file
unless every path has its `defer f.Close()`, and a `defer f.Close()` on a
writer drops the error from the final flush. In Python a file written outside
a `with` block is flushed whenever the collector runs. Rust closes the file
when the value is dropped, and a `BufWriter` dropped without `flush` loses
its last write without a word, because `Drop` cannot return an error.

AGL separates the two endings. Abandoning a resource is automatic and never
loses anything silently, because a type that can lose data must be finished
by name on every normal path, and the checker refuses a path that forgets.
The cost is that a resource cannot go in a list, a `var` or an ordinary
record.

## Values copy

Assigning, passing or storing a plain value never creates a second name for
the same mutable thing. There are no references and no pointers.

```rust title="AGL"
module app

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let first = [1, 2]
  var second = first
  second.push(3)
  io.console.print(f"{first.len()} {second.len()}")?
  return Ok(())
}
```

```text title="agl run"
2 3
```

`second.push(3)` leaves `first` alone. Storage is shared until one side
changes it, and a value with one owner is updated in place, so `push` in a
loop does not copy the list each time. A value is released when its last
reference goes. Values cannot form cycles, because a plain value is immutable
once built, so reference counting frees everything and a program cannot
observe the release.

| Kind | Types | Copied | Stored in data |
| --- | --- | --- | --- |
| Plain data | Built-in types, records, sums, newtypes, refinements, tuples, collections, function values | Freely | Yes |
| Handle | `Sender`, `Receiver`, `Locked` | Freely; copies name one object | Yes |
| Resource | Any `resource type`, such as `stream.Reader` and `stream.Writer` | Never | Only in another resource type |
| Second-class | Capabilities and tasks | Passed, never stored | No |

## The form

```rust title="AGL"
module app

import std.fs
import std.stream

pub fn save(files: Fs, path: String; content: String)
  -> Result<(), fs.Error | stream.Error | Cancelled>
{
  let out = files.create(path)?
  defer out.finish()?
  out.write_string(content)?
  return Ok(())
}

pub fn first_line(files: Fs, path: String) -> Result<String, fs.Error | stream.Error | Cancelled> {
  let source = files.open(path)?
  return Ok(source.read_line()?.or(""))
}
```

<!-- agl: file src/main_test.agl -->
```rust title="AGL"
module app

import std.fs
import std.stream

fn test_save_then_read(t: Test) -> Result<(), fs.Error | stream.Error | Cancelled> {
  save(t.io.fs, "note.txt", content: "first\nsecond\n")?
  t.equal(first_line(t.io.fs, "note.txt")?, want: "first")
  return Ok(())
}
```

```text title="agl test"
ok    app.test_save_then_read

1 test: 1 passed, 0 failed
```

`files.create` returns a writer, a `stream.Writer<fs.File>`. Its type
declares `requires finish`, so `save` must finish it, and
`defer out.finish()?` says so on the line after it is acquired.
`files.open` returns a reader. A reader holds nothing unsent, so its type
requires nothing: `source` releases itself when `first_line` returns.

A resource is also the authority to act on the one thing it owns. Its methods
take no capability: `source.read_line()` reads that file and nothing else,
which is less authority than an `Fs`. A function with a resource parameter is
therefore not pure: see [Capabilities](capabilities.md).

## Finished, given away or lent

A resource has exactly one owner. Each use of its name does one of three
things.

| Use | Written | Afterwards |
| --- | --- | --- |
| Lend it | `is_empty(journal)`, or a method that takes `self` or `mut self` | The caller still owns it; the callee may use it and may not finish it |
| Give it away | `seal(take journal)`, with `journal: take Journal` at the parameter; or `return journal` | The old name is dead |
| Finish it | A method that takes `take self`, such as `out.finish()` | The old name is dead |

`take` is written at the parameter and at the call, as `mut` is.

## Declaring a resource type

A package builds its own resource types from library ones. A resource may be
a field only of another resource type.

```rust title="AGL"
module app

import std.fs
import std.stream

resource type Journal requires close = { out: stream.Writer<fs.File>, entries: Int }

fn Journal.start(files: Fs, path: String) -> Result<Journal, fs.Error | Cancelled> {
  Ok(Journal(out: files.create(path)?, entries: 0))
}

fn Journal.add(mut self, line: String) -> Result<(), stream.Error | Cancelled> {
  self.out.write_string(f"{line}\n")?
  self.entries = self.entries + 1
  return Ok(())
}

fn Journal.close(take self) -> Result<Int, stream.Error | Cancelled> {
  self.out.finish()?
  return Ok(self.entries)
}

fn is_empty(journal: Journal) -> Bool {
  journal.entries == 0
}

fn seal(journal: take Journal) -> Result<Int, stream.Error | Cancelled> {
  if is_empty(journal) {
    journal.add("nothing to report")?
  }
  return journal.close()
}

pub fn write_all(files: Fs, lines: List<String>)
  -> Result<Int, fs.Error | stream.Error | Cancelled>
{
  let journal = Journal.start(files, "journal.txt")?
  for line in lines {
    journal.add(line)?
  }
  return seal(take journal)
}
```

<!-- agl: file src/main_test.agl -->
```rust title="AGL"
module app

import std.fs
import std.stream

fn test_journal_counts_and_writes(t: Test) -> Result<(), fs.Error | stream.Error | Cancelled> {
  t.equal(write_all(t.io.fs, ["opened", "closed"])?, want: 2)
  t.equal(t.io.fs.read_string("journal.txt")?, want: "opened\nclosed\n")
  t.equal(write_all(t.io.fs, [])?, want: 1)
  return Ok(())
}
```

```text title="agl test"
ok    app.test_journal_counts_and_writes

1 test: 1 passed, 0 failed
```

| Part | Rule |
| --- | --- |
| `requires close` | Names the finishing methods. A value must be finished by one of them, returned or given away on every path that leaves normally. Several are written `requires commit \| rollback` |
| A field whose type declares `requires` | The holding type must declare `requires` too (`resource-requires-missing`): `Journal` holds a writer |
| `fn Journal.close(take self)` | A finishing method. It finishes each resource field |
| `fn Journal.add(mut self, …)` | Changes the type's own fields. A `let` binding of a resource may call it, because a resource has one owner |
| No `requires` | The value may be left unfinished: it releases itself |

`write_all` owns the journal, lends it to `add`, and gives it to `seal`,
which lends it to `is_empty` and finishes it with `close`.

## `defer`

`defer` states a finishing call where the resource is acquired.

- `defer` takes one call. The call runs when the enclosing block exits
  normally: by reaching its end, or by `return`, `break` or `continue`.
  Deferred calls run in reverse order.
- A deferred call does not run on a failure exit, which is leaving through
  `?`, a trap or cancellation.
- With a trailing `?`, an `Err` from the deferred call becomes the function's
  result, so the error from a flush or a close is never dropped.

`return Err(…)` is a `return`: the deferred call runs. Only `?` leaves as a
failure.

## Cleanup after a failure

On a path that leaves through `?`, a trap or cancellation, the runtime runs
the resource's abandon action, whatever its type declares. For a writer the
abandon action closes without committing. For a transaction it rolls back.

```rust title="AGL"
module app

import std.fs
import std.stream

pub type Blank = { line_number: Int }

fn checked(line: String; line_number: Int) -> Result<String, Blank> {
  if line.is_empty() {
    return Err(Blank(line_number))
  }
  return Ok(line)
}

pub fn save_lines(files: Fs, path: String; lines: List<String>)
  -> Result<(), Blank | fs.Error | stream.Error | Cancelled>
{
  let out = files.create(path)?
  defer out.finish()?
  var line_number = 1
  for line in lines {
    out.write_string(checked(line, line_number: line_number)?)?
    line_number = line_number + 1
  }
  return Ok(())
}
```

<!-- agl: file src/main_test.agl -->
```rust title="AGL"
module app

import std.fs
import std.stream

fn test_a_failed_save_commits_nothing(t: Test) -> Result<(), fs.Error | stream.Error | Cancelled> {
  t.equal(save_lines(t.io.fs, "good.txt", lines: ["first", "second"]), want: Ok(()))
  t.equal(t.io.fs.read_string("good.txt")?, want: "firstsecond")
  t.equal(save_lines(t.io.fs, "bad.txt", lines: ["first", ""]), want: Err(Blank(2)))
  t.equal(t.io.fs.read_string("bad.txt"), want: Err(fs.NotFound("bad.txt")))
  return Ok(())
}
```

```text title="agl test"
ok    app.test_a_failed_save_commits_nothing

1 test: 1 passed, 0 failed
```

The second `save_lines` wrote `first`, then left through `?` at the blank
line. The deferred `finish` did not run, the writer was abandoned, and
`bad.txt` does not exist: a half-written file is never committed.

A failure is a returned value, and that includes cancellation. Cleanup that
must do I/O is ordinary code at the place where the result comes back: there
is no failure form of `defer`.

## What the compiler rejects

### A resource not finished

```rust title="AGL, rejected"
module app

import std.fs
import std.stream

pub fn save(files: Fs, path: String; content: String)
  -> Result<(), fs.Error | stream.Error | Cancelled>
{
  let out = files.create(path)?
  out.write_string(content)?
  return Ok(())
}
```

```text title="agl check"
src/main.agl:9:7-9:10: error[resource-value-not-finished] `out` (`stream.Writer<fs.File>`) must be finished on every path that leaves normally, and is not: finish it with `finish` or `defer` that call, return it, or pass it on with `take`
  related 11:3-11:16: `out` is still held when this path leaves
  docs: agl explain resource-value-not-finished
```

Add `defer out.finish()?` on the line after `out` is bound.

### A resource used after it was given away

```rust title="AGL, rejected"
module app

import std.fs
import std.stream

pub fn save(files: Fs, path: String; content: String)
  -> Result<(), fs.Error | stream.Error | Cancelled>
{
  let out = files.create(path)?
  out.finish()?
  out.write_string(content)?
  return Ok(())
}
```

```text title="agl check"
src/main.agl:11:3-11:6: error[resource-value-consumed] `out` was given away, so it can no longer be used: a resource or task has one owner
  related 10:3-10:6: `out` is given away here
  docs: agl explain resource-value-consumed
```

Write before finishing: `finish` takes the writer, and the name is dead after
it.

### A lent resource finished

```rust title="AGL, rejected"
module app

import std.fs
import std.stream

fn write_line(out: stream.Writer<fs.File>, line: String) -> Result<(), stream.Error | Cancelled> {
  out.write_string(line)?
  return out.finish()
}

pub fn save(files: Fs, path: String) -> Result<(), fs.Error | stream.Error | Cancelled> {
  let out = files.create(path)?
  defer out.finish()?
  return write_line(out, "first")
}
```

```text title="agl check"
src/main.agl:8:10-8:13: error[resource-loan-consumed] `out` (`stream.Writer<fs.File>`) is lent to this function, so it may be used but not finished or given away: take `out` with `take` to own it
  fix (review): take `out` with `take`
    6:20-6:20 -> "take "
  docs: agl explain resource-loan-consumed
```

Either `write_line` only writes, and the `out.finish()` in it goes, or it
owns the writer: then its parameter is `out: take stream.Writer<fs.File>`,
the call is `write_line(take out, "first")`, and the `defer` in `save` goes.

### A resource in a collection

```rust title="AGL, rejected"
module app

import std.fs
import std.stream

pub fn open_all(files: Fs, paths: List<String>) -> Result<Int, fs.Error | Cancelled> {
  var sources: List<stream.Reader<fs.File>> = []
  for path in paths {
    sources.push(files.open(path)?)
  }
  return Ok(sources.len())
}
```

```text title="agl check"
src/main.agl:7:16-7:44: error[resource-storage-forbidden] `List<stream.Reader<fs.File>>` is a collection of resources: a resource has one owner, so it cannot be an element; keep each in a `let` binding or a field of another resource type
  docs: agl explain resource-storage-forbidden
```

Handle each file in the loop body, where its reader is a `let` binding that
ends with the iteration. A `var`, a field of an ordinary record and a channel
message are the same diagnostic.

### A `defer` of something that is not a call

```rust title="AGL, rejected"
module app

import std.fs
import std.stream

pub fn save(files: Fs, path: String; keep: Bool)
  -> Result<(), fs.Error | stream.Error | Cancelled>
{
  let out = files.create(path)?
  defer if keep { out.finish()? }
  out.write_string("draft")?
  return Ok(())
}
```

```text title="agl check"
src/main.agl:10:9-10:34: error[resource-defer-target-invalid] `defer` takes one call, such as `defer out.finish()?`: the call that finishes a resource, run when the block exits normally
  docs: agl explain resource-defer-target-invalid
```

A choice between endings is made at the end of the block, not in a `defer`.

## Coming from another language

| Language | Closing a file | The error from the final flush | A forgotten close |
| --- | --- | --- | --- |
| AGL | `defer out.finish()?` | Becomes the function's result | `resource-value-not-finished`, from `agl check` |
| Go | `defer f.Close()` | Dropped, unless a closure assigns it to a named result | The file stays open until the collector finalises it |
| Rust | Automatic, by `Drop` | Dropped by `Drop`; call `flush()` or `sync_all()` first | Cannot be forgotten; the flush error can |
| Python | `with open(path) as f:` | Raised from the `with` block | Closed when the collector runs |
| Java | `try (var out = …) { }` | Thrown, or suppressed behind an earlier exception | A leak |

Lending and `take` are a small part of Rust's ownership: there are no
lifetimes and no borrowed references, because only resources are linear and
plain values copy. A Go `defer` runs on every exit, a panic included. An AGL
`defer` runs only on a normal exit, and the abandon action covers the rest.

## Not built yet

- Under `agl run`, `Fs` and `Net` are not built yet, so no program can open
  a file or a connection outside a test. Every example on this page runs
  under `agl test`, on the simulated file system.
- `agl test --copies` and `agl query copies` of one function, which report
  where a buffer is copied, are not built yet.
  [`agl query copies`](../toolchain/query.md#agl-query-copies) lists the copies
  made in a loop.

## Look it up

- `agl explain resource-value-not-finished`, `resource-value-consumed`,
  `resource-loan-consumed`, `resource-storage-forbidden` and
  `resource-defer-target-invalid` print each rule shown above. The rest of
  the area: `resource-take-target-invalid`, `resource-wrapped-call-forbidden`,
  `resource-requires-missing`, `resource-requires-type-invalid`,
  `resource-requires-method-duplicate`, `resource-requires-method-unknown`
  and `resource-requires-method-invalid`.
  [`resource` diagnostics](../toolchain/diagnostics/resource.md) lists them
  all. A closure that uses a surrounding resource is
  `closure-resource-capture-forbidden`: see [Closures and iteration](closures.md).
- The [specification](https://claude.ai/artifact/TJxeMXqixYmDNkVNbEWp76),
  section 10, defines memory, the table of copies, the eight resource rules
  and `defer`.
- [Errors and traps](errors.md) covers `?` and traps. [Concurrency](concurrency.md)
  covers a resource that a spawned task takes.
