# Capabilities

A function affects the world only through a capability value passed to it.
`main` receives the one `Io`, and every other function gets what its caller
hands it. A function with no capability parameter is pure: the same arguments
give the same result.

## The problem

In Go, Rust, Python and TypeScript any function may read the clock, open a
file or make a network call, and its signature does not say so. A reader
cannot tell what `parse(text)` touches without reading its body and the body
of everything it calls. A dependency three levels down can open a socket. A
test of code that reads the real clock or the real disk gives a different
answer on another day or another machine.

AGL has no globals, no ambient I/O and no way to construct a capability in
ordinary code. The cost is one more parameter on every function that has an
effect, threaded from `main` down to the call that needs it.

## The form

```rust title="AGL"
module app

import std.time

fn greeting(name: String) -> String { f"hello, {name}" }

fn greet(console: Console, name: String) -> Result<(), Cancelled> {
  console.print(greeting(name))
}

fn pause(clock: Clock) -> Result<(), Cancelled> {
  clock.sleep(time.ms(5))
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  greet(io.console, "Ada")?
  pause(io.clock)?
  greet(io.console, "Grace")?
  return Ok(())
}
```

```text title="agl run"
hello, Ada
hello, Grace
```

`greeting` takes no capability, so it cannot print, sleep or read anything.
`greet` takes a `Console` and can do nothing but use the console. `pause`
takes a `Clock` and can do nothing but read the time and sleep. Only `main`
holds the whole `Io`.

## `main` receives `Io`

The entry point is
`pub fn main(io: Io, args: List<String>) -> Result<(), E>`, or the same with a
[capability type](#capability-types) in place of `Io`. The runtime makes
the `Io`, and no program can make another. Each part of `Io` is a field, and
each field is a capability of its own.

| Type | Obtained from | Grants |
| --- | --- | --- |
| `Io` | `main`, and the parameter of a closure given to `g.spawn`, `io.within`, `io.isolate` or `io.shielded` | Everything below, plus task groups and deadlines |
| `Console` | `io.console` | Standard input and output |
| `Log` | `io.log` | Structured log lines on standard error |
| `Clock` | `io.clock` | Reading the time, sleeping and timers |
| `Fs` | `io.fs` | Files |
| `Net` | `io.net` | Network connections |
| `Env` | `io.env` | Environment variables and the platform |
| `Rand` | `io.rand` | Secure random bytes |
| `Proc` | `io.proc` | Running other programs |
| `Foreign` | `io.native` | Calling C: see [Foreign functions](#foreign-functions) |
| `Group<Io>` | `io.group` | Spawning tasks into one group |
| `TaskScope` | `io.scope` | Waiting for the program's own tasks: groups, deadlines, channels and locks |

An operation that can block returns a `Result` whose error includes
`Cancelled`, printing included, so `console.print(text)` is followed by `?` or
returned. [Concurrency](concurrency.md) explains when `Cancelled` arrives.

## A function takes the narrowest capability it needs

A parameter of type `Console` says more than a parameter of type `Io`: the
reader of the signature knows the function prints and does nothing else.
`agl api` writes that fact into the module's interface file as a `reaches`
line, so a change in what a public function reaches shows in review. For the
program above:

```text title="agl api"
wrote src/api.agli
```

```text title="src/api.agli"
module app

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled>
  reaches Io
```

A capability can also be narrowed in place, in two ways. Some calls give a
type with fewer operations:

| Call | Result | What it can do |
| --- | --- | --- |
| `files.read_only()` | `FsRead` | Read and list files |
| `files.add_only()` | `FsAdd` | Create files and directories where nothing exists |
| `net.connect_only()` | `NetConnect` | Connect to other hosts |
| `net.listen_only()` | `NetListen` | Accept connections |
| `console.print_only()` | `ConsolePrint` | Print |

The others keep the type and limit what it reaches:

| Call | Result |
| --- | --- |
| `files.dir("data")` | The same type, limited to that directory |
| `net.only(hosts: ["api.example.com"])` | The same type, limited to those hosts |
| `proc.only(programs: ["git"])` | A `Proc` that runs only those programs, compared by the name given to `run` |

`dir` also works on an `FsRead` and an `FsAdd`, and `only` on a `NetConnect`
and a `NetListen`. No call leads back to the wider capability.

An operation that the type leaves out does not compile. A path, a host or a
program outside the limit returns a `Denied` error, and an `FsAdd` returns
`Exists` for a path that is taken.

```rust title="AGL"
module app

import std.fs

pub fn load(files: FsRead, name: String) -> Result<String, fs.Error | Cancelled> {
  files.read_string(name)
}

pub fn save(files: FsAdd, name: String) -> Result<(), fs.Error | Cancelled> {
  files.write_string(name, content: "new")
}
```

<!-- agl: file src/main_test.agl -->
```rust title="AGL"
module app

import std.fs
import std.testing

fn test_a_narrowed_fs_refuses_the_rest(t: Test) -> Result<(), fs.Error | Cancelled> {
  testing.file(t.io, "data/a.txt", content: "hello")
  testing.file(t.io, "b.txt", content: "secret")
  let data = t.io.fs.dir("data")
  t.equal(load(data.read_only(), "a.txt")?, want: "hello")
  t.equal(load(data.read_only(), "../b.txt"), want: Err(fs.Denied("../b.txt")))
  t.equal(save(data.add_only(), "c.txt"), want: Ok(()))
  t.equal(save(data.add_only(), "a.txt"), want: Err(fs.Exists("a.txt")))
  return Ok(())
}
```

```text title="agl test"
ok    app.test_a_narrowed_fs_refuses_the_rest

1 test: 1 passed, 0 failed
```

Neither function can leave `data/`. `load` cannot write, and `save` cannot
read, replace or remove a file, whatever path the caller passes. The test runs on the simulated `Io` that every test gets:
see [Tests](tests.md).

Narrowing is written at the call, so a reader sees each place where authority
shrinks. An `Fs` passed where an `FsRead` is expected is an error:

<!-- agl: new -->
```rust title="AGL, rejected"
module app

import std.fs

fn load(files: FsRead, name: String) -> Result<String, fs.Error | Cancelled> {
  files.read_string(name)
}

pub fn main(io: Io, args: List<String>) -> Result<(), fs.Error | Cancelled> {
  io.console.print(load(io.fs, "a.txt")?)?
  return Ok(())
}
```

<!-- agl: exit 1 -->
```text title="agl check"
src/main.agl:10:25-10:30: error[type-value-mismatch] expected `FsRead`, found `Fs`
  fix (safe): narrow it with `.read_only()`
    10:30-10:30 -> ".read_only()"
  docs: agl explain type-value-mismatch
```

`agl fix` adds the call.

The clients of `std.http` take a `NetConnect`. `http.serve` takes a `NetListen`
after the `Io` that its handlers run with:

<!-- agl: new -->
```rust title="AGL"
module app

import std.http

pub fn home(net: NetConnect) -> Result<http.Response, http.Error | Cancelled> {
  http.get(net, "http://api.example.com/")
}

fn answer(io: Io, req: http.Request) -> http.Response {
  io.log.info(req.url)
  return http.text(200, "ok")
}

pub fn run(io: Io, net: NetListen) -> Result<(), http.Error | Cancelled> {
  http.serve(io, net, host: "127.0.0.1", port: 8080, handler: answer)
}

pub fn main(io: Io, args: List<String>) -> Result<(), http.Error | Cancelled> {
  run(io, io.net.listen_only().only(hosts: ["127.0.0.1"]))
}
```

<!-- agl: run check -->

## Capability types

A function that reads files, logs and starts tasks needs three capabilities,
and `Io` would hand it every other one too. A `capability type` declares the
few it needs as one parameter:

<!-- agl: new -->
```rust title="AGL"
module app

import std.fs

pub capability type AppIo = { files: Fs, out: ConsolePrint }

capability type ImportIo = { input: FsRead, output: FsAdd }

fn import_one(io: ImportIo, name: String) -> Result<String, fs.Error | Cancelled> {
  let text = io.input.read_string(name)?
  io.output.write_string(name, content: text.upper())?
  return Ok(f"{name}: {text.len()}")
}

pub fn main(io: AppIo, args: List<String>) -> Result<(), fs.Error | Cancelled> {
  io.files.make_dir("in")?
  io.files.make_dir("out")?
  io.files.write_string("in/a.txt", content: "hello")?
  let work = ImportIo(input: io.files.dir("in").read_only(), output: io.files.dir("out").add_only())
  let done = work.group(fn(g) {
    g.spawn(fn(t) { import_one(t, "a.txt") })
      .join()
  })?
  io.out.print(done)?
  io.out.print(io.files.read_string("out/a.txt")?)?
  return Ok(())
}
```

```text title="agl run"
a.txt: 5
HELLO
```

`import_one` can read from `in/` and add files to `out/`, and nothing else.
Each part has the type of one capability, and the constructor takes the
parts by label from capabilities that the caller already holds, so a value
never grants more than its maker had. The cost is the declaration, and a
value built at each place that changes what may be reached.

Every capability type also has `group`, `within`, `shielded`, `isolate`,
`checkpoint` and `scope`, and is accepted wherever a channel or a lock takes
an `Io`: waiting for the program's own tasks is not access to the world.
Sleeping needs a `Clock` part. A body receives the type it was called with.
In `work.group(fn(g) { … })` above, `t` is an `ImportIo` whose parts keep
their limits and follow the task's cancellation.

`main` may take a capability type that its own package declares `pub`, in
place of `Io`. The runtime passes the parts, and the declaration is then the
list of what the whole program may reach. `agl api` writes that list into the
interface file:

```text title="agl api"
wrote src/api.agli
```

```text title="src/api.agli"
module app

pub capability type AppIo = { files: Fs, out: ConsolePrint }

pub fn main(io: AppIo, args: List<String>) -> Result<(), Cancelled | fs.Error>
  reaches AppIo(ConsolePrint, Fs)
```

`TaskScope` is the smallest of these types and has no parts. A function that
only waits on tasks, channels or locks takes one, and its caller passes
`io.scope`.

A part is one capability. `Io`, a `Group`, a `TaskScope`, another capability
type and plain data are not parts:

<!-- agl: new -->
```rust title="AGL, rejected"
module app

capability type Output = { out: ConsolePrint, text: String }

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print("hello")
}
```

<!-- agl: exit 1 -->
```text title="agl check"
src/main.agl:3:53-3:59: error[capability-part-invalid] a part of `Output` is one capability, such as `FsRead` or `Log`, and `String` is not a capability: pass the value as a parameter of its own
  docs: agl explain capability-part-invalid
```

A value of a capability type is a capability itself, and the next section
holds for it.

## A capability cannot be stored

Capability values are second-class. Tasks are too.

| A capability may be | A capability must not be |
| --- | --- |
| A parameter | A field of a record or a variant, except a part of a capability type |
| A `let` binding | The type a newtype wraps, as in `type Key = new Net` |
| An argument | A `var` |
| The direct result of a named function | An element of a tuple or a collection |
| | A type argument, as in `Option<Clock>` |
| | The result of a closure, or a channel message |
| | Captured by a closure |

These rules keep every capability on the stack of the scope that created it.
Nothing can put authority into stored data, so a value that arrives from
anywhere, a record, a list, a message, carries none. The cost is that an
object holding its own logger or its own client, a common shape in Go and
Java, cannot be written: the capability is passed to each call that uses it.

A closure that needs a capability declares a parameter for it. That is how a
spawned task gets its own `Io`: `g.spawn(fn(t) { fetch(t, url) })`.

## Purity is read from the signature

A function is pure when no parameter, the receiver included, is a capability,
a task or a resource. Nothing is declared and nothing is inferred: the
parameter list is the whole answer. A pure function may still trap, and it
may fail to terminate.

Library functions that decide how often their argument runs, such as `map`,
`filter`, `fold` and `sort_by`, accept only pure functions. Effectful
iteration uses a `for` loop.

```rust title="AGL"
module app

fn greeting(name: String) -> String { f"hello, {name}" }

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let lines = ["Ada", "Grace"].map(fn(name) { greeting(name) })
  for line in lines {
    io.console.print(line)?
  }
  return Ok(())
}
```

```text title="agl run"
hello, Ada
hello, Grace
```

Contracts, refinements, constants and operator methods must be pure as well:
see [Contracts and refinements](contracts.md). A channel `Sender` or
`Receiver` is an ordinary value that can be stored, and each operation on one
takes an `Io`, a `TaskScope` or a capability type, so a pure function can hold
a channel and cannot use it.

## Foreign functions

`foreign fn` binds a C function, and `foreign resource type` a C handle. The
text after `=` is the C symbol. Foreign code sits outside every guarantee of
the language, so it is off until a person turns it on: a package may declare
foreign items only when the root `agl.toml` lists it under
`[grants] foreign`.

```rust title="AGL, rejected"
module app

@trusted_pure
foreign fn compress_bound(size: Int) -> Int = "ZSTD_compressBound"

pub fn bound(size: Int) -> Int {
  compress_bound(size)
}
```

```text title="agl check"
src/main.agl:4:12-4:26: error[foreign-grant-missing] foreign function `compress_bound` is declared in package `app`, which `[grants] foreign` in agl.toml does not list: foreign code is off until a human grants it
  docs: agl explain foreign-grant-missing
```

The grant is two lines in the manifest, and a review sees them:

<!-- agl: file agl.toml -->
```toml title="agl.toml"
[package]
name = "app"
version = "0.1.0"
edition = "2027"

[grants]
foreign = ["app"]
```

<!-- agl: run check -->

With the grant, `agl check` accepts the program.

### A foreign function names its authority

C can do anything the process can, and the checker cannot look inside it. A
foreign function states in its declaration what lets a caller run it, in one
of three forms:

| Form | For |
| --- | --- |
| A parameter of type `Foreign`, passed as `io.native` | A function that acts, or that makes a resource |
| A parameter of a foreign resource type, lent or with `take` | A function that acts on that one thing: the handle is the authority |
| `@trusted_pure` on the line above | A function that only computes a result from its arguments |

<!-- agl: new -->
<!-- agl: file agl.toml
[package]
name = "app"
version = "0.1.0"
edition = "2027"

[grants]
foreign = ["app"]
-->

```rust title="AGL"
module app

foreign resource type Stream = "ZSTD_freeCStream"

foreign fn stream_new(native: Foreign) -> Option<Stream> = "ZSTD_createCStream"

foreign fn stream_size(s: Stream) -> Int = "ZSTD_sizeof_CStream"

@trusted_pure
foreign fn compress_bound(size: Int) -> Int = "ZSTD_compressBound"

pub fn new_size(native: Foreign) -> Int {
  match stream_new(native) {
    Some(s) => stream_size(s),
    None => 0,
  }
}

pub fn room(size: Int) -> Int {
  compress_bound(size)
}
```

<!-- agl: run check -->

`Foreign` is not passed to C. It has no methods and no narrower type, and it
may be a part of a [capability type](#capability-types): a function whose
capability type has no `Foreign` part cannot make a foreign call that needs
one.

`@trusted_pure` is the word of the function's author, and nothing checks it.
A call of such a function is pure, so a contract may make one. A wrong mark
hides an effect from every caller. The mark on a function whose signature has
a `Foreign` or a foreign resource type is
[`syntax-attribute-forbidden`](../toolchain/diagnostics/syntax.md#syntax-attribute-forbidden).

A function in none of the three forms is refused:

<!-- agl: new -->
<!-- agl: file agl.toml
[package]
name = "app"
version = "0.1.0"
edition = "2027"

[grants]
foreign = ["app"]
-->

```rust title="AGL, rejected"
module app

foreign fn now_ms() -> Int = "now_ms"
```

```text title="agl check"
src/main.agl:3:12-3:18: error[foreign-capability-missing] foreign function `now_ms` names no authority to run C: take a `native: Foreign` parameter, which a caller passes as `io.native`, or mark it `@trusted_pure` if it only computes a result from its arguments
  fix (review): take `native: Foreign` first
    3:19-3:19 -> "native: Foreign"
  docs: agl explain foreign-capability-missing
```

The fix adds the parameter, and each caller then passes `io.native`. The rule
holds in a dependency as well, whatever the grants say.

### Rules for a foreign declaration

| Rule | Detail |
| --- | --- |
| The symbol | A C identifier. Anything else is [`foreign-symbol-invalid`](../toolchain/diagnostics/foreign.md#foreign-symbol-invalid) |
| What crosses | Integers, floats and `Bool` by value, `Bytes` and `String` lent for the call, and foreign resource types. A record, a sum type, a collection or a `Char` is [`foreign-signature-type-invalid`](../toolchain/diagnostics/foreign.md#foreign-signature-type-invalid). A character crosses as its code point, `Int(c)` |
| No receiver | A foreign function is not a method: `self` is [`foreign-receiver-forbidden`](../toolchain/diagnostics/foreign.md#foreign-receiver-forbidden) |
| Capabilities | `Foreign` is the one capability a signature may hold. `Io`, `Fs`, a capability type or any other is [`foreign-signature-type-invalid`](../toolchain/diagnostics/foreign.md#foreign-signature-type-invalid), since nothing holds C to less than everything |
| Purity | A call of a `@trusted_pure` function is pure. A call that passes a `Foreign` or a resource is not |

## What the compiler rejects

### A capability that was not passed

```rust title="AGL, rejected"
module app

fn greet(name: String) -> Result<(), Cancelled> {
  io.console.print(f"hello, {name}")
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  greet("Ada")
}
```

```text title="agl check"
src/main.agl:4:3-4:5: error[name-value-unknown] unknown name `io`: not a local, a parameter, an item of this module, or a module imported in this file
  docs: agl explain name-value-unknown
```

`io` is a parameter of `main` and nothing more. Add a `console: Console`
parameter to `greet` and pass `io.console` at the call.

### A print with no capability

```rust title="AGL, rejected"
module app

pub fn greet(name: String) {
  print(f"hello, {name}")
}
```

```text title="agl check"
src/main.agl:4:3-4:8: error[foreign-print-call] printing goes through a capability: `io.console.print(…)` or `io.log.info(…)`
  docs: agl explain foreign-print-call
```

There is no global `print`. Take a `Console` or a `Log` and call its method.

### A capability in a field

```rust title="AGL, rejected"
module app

type App = { name: String, console: Console }

fn start(app: App) -> Result<(), Cancelled> {
  app.console.print(app.name)
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  start(App(name: "demo", console: io.console))
}
```

```text title="agl check"
src/main.agl:3:37-3:44: error[capability-storage-forbidden] `Console` is a capability, a second-class type: it may be a parameter, a `let` binding or a function's result, but not stored in a type argument, a tuple or a field
  docs: agl explain capability-storage-forbidden
```

Remove the field and pass the `Console` to `start` as its own parameter.
`var out = io.console` is the same diagnostic: bind a capability with `let`.

### A closure that captures a capability

```rust title="AGL, rejected"
module app

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let names = ["Ada", "Grace"]
  let lengths = names.map(fn(name) {
    io.log.info(name)
    return name.len()
  })
  io.console.print(f"{lengths.len()}")?
  return Ok(())
}
```

```text title="agl check"
src/main.agl:6:5-6:7: error[closure-capability-capture-forbidden] this closure captures `io`, a capability (`Io`): a closure that needs it takes it as a parameter
  related 5:27-5:29: the closure
  docs: agl explain closure-capability-capture-forbidden
```

The function given to `map` must be pure, and a capture would make it
impure without changing its type. Write the loop as `for name in names { }`
and log inside it.

## Coming from another language

| Language | Printing a line | Who may do it |
| --- | --- | --- |
| AGL | `console.print(line)?` | A function that was passed a `Console` or an `Io` |
| Go | `fmt.Println(line)` | Any function that imports `fmt` |
| Rust | `println!("{line}")` | Any function |
| Python | `print(line)` | Any function |
| Haskell | `putStrLn line` | A function whose type is in `IO` |

Haskell also reads effects from the type, as one `IO` for everything. AGL
splits the authority into parts, so a signature says which effect. A Go
`context.Context` parameter is the nearest habit: AGL's `Io` is threaded the
same way, and carries the deadline and cancellation as well as the authority.

An object that stores its dependencies, such as a Go struct with a
`*log.Logger` field or a Java class with an injected client, becomes a record
of plain data and functions that take the capability beside it.

## Not built yet

- The streaming `http` calls `fetch`, `upload` and `serve_streams` are not
  built yet, under the simulated `Io` or the real one: the program stops with
  exit status 2 at the first call. Under the real `Io`, `https` URLs are
  refused with `http.Error.Protocol`.

- Calling a foreign function is not built yet. `agl check` checks the
  declaration and every call, and `agl run` stops with exit status 2 at the
  first call.

## Look it up

- `agl explain capability-storage-forbidden`, `capability-part-invalid` and
  `closure-capability-capture-forbidden` print each rule with an example and
  its fix. [`capability` diagnostics](../toolchain/diagnostics/capability.md)
  lists the area.
- `agl explain foreign-capability-missing` prints the rule for foreign
  functions. [`foreign` diagnostics](../toolchain/diagnostics/foreign.md)
  lists the area.
- `test-simulation-forbidden` and `test-system-io-forbidden` keep the
  simulated and the real `Io` apart: see [Tests](tests.md).
- The [specification](https://claude.ai/artifact/TJxeMXqixYmDNkVNbEWp76),
  section 8, defines the capability types, purity, narrowing and foreign
  functions. Section 13 lists the methods of each capability.
- [Values and resources](resources.md) covers the values that carry authority over one
  thing, such as an open file. [Concurrency](concurrency.md) covers groups,
  tasks and deadlines.
- Tour lesson: [Capabilities](../tour/08-capabilities.md).
