# 8. Capabilities and purity

!!! note "Draft 0.1, revision 1020, copied 2 January 2027"
    This page is a copy of the specification's text and is not edited here.
    The specification states the language; aglet does not build all of it
    yet. [Status](../status.md) lists what is built, and each page under
    [The language in brief](../language/index.md) has a "Not built yet"
    section where aglet is behind.

A function can affect the world only through a capability value passed to it. There are no globals, no ambient I/O and no way to construct a capability in ordinary code.

| Type | Obtained from | Grants |
| --- | --- | --- |
| `Io` | `main`, `io.within`, `io.isolate`, `io.shielded`, `g.spawn`, a handler's parameter | Everything below, plus task groups and deadlines |
| `Clock` | `io.clock` | Reading the time, sleeping and timers |
| `Net` | `io.net` | Opening connections and listening for them |
| `NetConnect` | `net.connect_only()` | Opening connections |
| `NetListen` | `net.listen_only()` | Listening for connections |
| `Fs` | `io.fs` | Files: reading, writing, renaming and removing |
| `FsRead` | `fs.read_only()` | Reading and listing files |
| `FsAdd` | `fs.add_only()` | Adding files and directories that do not exist yet |
| `Rand` | `io.rand` | Secure random bytes. `std.rand` builds on it |
| `Env` | `io.env` | Environment variables and the platform |
| `Proc` | `io.proc` | Running other programs |
| `Console` | `io.console` | Standard input and output |
| `ConsolePrint` | `console.print_only()` | Standard output |
| `Log` | `io.log` | Structured log output |
| `Foreign` | `io.native` | Calling C functions |
| `Group<C>` | `io.group` | Spawning tasks into one group. `g.io` is the group's own `C`, the type of the capability that opened it |
| `TaskScope` | `io.scope` | Task groups, deadlines, channels and locks. Nothing outside the program |
| A capability type | Its constructor | What its parts grant, and what `TaskScope` grants. See “Capability types” below |

**Second-class values.** Capability values and `Task` values are second-class.

- They may be a parameter, a `let` binding, an argument, or the direct result of a named function.
- They must not be a field, a tuple element, a collection element, a type argument, a `var`, a closure's result, or a channel message (capability-storage-forbidden). A closure outlives the call that made it, so returning one from a closure stores it. There are two exceptions: a capability type may hold capabilities as its parts, because its values are second-class themselves, and Group is written with the type of capability it hands out.
- A closure must not capture one (closure-capability-capture-forbidden), except that a function literal written directly as the argument of `within` or `shielded` may capture a `Task`, which it takes or borrows as section 10, rule 7 says for a resource. That literal runs once, in the calling task, before the call returns. A closure that needs authority declares a parameter for it, as in `g.spawn(fn(t) { fetch(t, url) })`.

These rules keep every capability on the stack of the scope that created it. Nothing can smuggle authority into stored data, and a task cannot outlive its group.

**Purity.** A function is pure when no parameter, including the receiver, has a second-class type or a resource type. Purity is read from the signature; nothing is declared and nothing is inferred.

- A pure function's result depends only on its arguments, with one exception: the order in which a `Map` or a `Set` is walked, and which entry its `pop` takes, neither of which is specified (section 13). It may still trap, and it may fail to terminate.
- Contracts, laws, refinements, constants and operator methods must be pure.
- Library functions that take a function and decide how often it runs, such as `map`, `filter`, `fold` and `sort_by`, accept only pure functions. Effectful iteration uses a `for` or `while let` loop (section 7).
- A function that calls its argument exactly once per item, in order, does not decide how often it runs. It may take an impure function: `task.each` is one (section 11).

**Scope.** A task always runs in one innermost scope: the body of the nearest `group`, `spawn`, `within`, `isolate` or `shielded` that it is executing. That scope's deadline and cancellation state govern every blocking operation the task makes, through a capability or on a resource. A blocking operation in a cancelled scope returns `Err(Cancelled)` at once. A capability is always used in the scope it came from, because it cannot be captured. A resource can be lent to an inner scope (section 10), and its calls then follow the inner scope.

**Narrowing.** Pass the narrowest capability a function needs. Access only shrinks on its way down: a capability comes only from a wider one, and no call leads back to the wider one. `agl api` lists what each public function reaches.

| Call | Result | Limits |
| --- | --- | --- |
| `fs.read_only()` | An `FsRead` | Operations: it has no method that writes or removes |
| `fs.add_only()` | An `FsAdd` | Operations: it can’t read, replace, rename or remove. A path that exists is `Err(Exists(path))` |
| `net.connect_only()` | A `NetConnect` | Operations: it can’t listen |
| `net.listen_only()` | A `NetListen` | Operations: it can’t connect |
| `console.print_only()` | A `ConsolePrint` | Operations: it can’t read standard input |
| `fs.dir("data")` | The same type: `Fs`, `FsRead` or `FsAdd` | Values: it sees only that directory |
| `net.only(hosts: ["api.example.com"])` | The same type: `Net`, `NetConnect` or `NetListen` | Values: only those hosts |
| `proc.only(programs: ["git"])` | A `Proc` | Values: it starts only those programs, by the exact name passed to `run` |

1. **Operations are in the type.** Code that holds an `FsRead` and calls `remove` is error name-member-unknown, and code that passes it on as an `Fs` is error type-value-mismatch. Neither compiles, so a library written in AGL can’t do more than its caller’s types allow.
2. **Places are in the value.** A path, host or program outside the limit returns a `Denied` error when the program runs.
3. **Narrowing is written.** An `Fs` passed where an `FsRead` is expected is error type-value-mismatch, and the safe fix adds `.read_only()`. There is no implicit conversion, so a reader sees each place where access gets smaller.

```text
fn caption(files: FsRead, name: String) -> Result<String, fs.Error | Cancelled> {
  let text = files.read_string(name)?
  files.remove(name)?               // error name-member-unknown: FsRead has no method remove
  return Ok(text)
}

let text = caption(io.fs.dir("photos").read_only(), "cat.txt")?
```

A narrower type exists only where the smaller set of operations can’t do the harm of the larger one. The other capabilities have none, for these reasons:

- **`Clock`, `Rand` and `Log`** each grant one harmless kind of thing. `Log` can only write.
- **`Env`** hands out plain text. A function that needs one variable takes its value as a `String`, and `main` reads it.
- **`Proc`** can run any program, and the program it starts is not limited by these rules. Treat `Proc` as full access, with `only` as well as without it.
- **Writing without removing** has no type, because replacing a file destroys its contents as surely as removing it. `FsAdd` is the form that can’t destroy anything.

**Capability types.** A function or a task often needs two or three capabilities. A capability type names them as one parameter, so that the function need not take the whole `Io`:

```text
pub capability type ImportIo = { input: FsRead, output: FsAdd, log: Log }

fn import_all(io: ImportIo, names: List<String>) -> List<Result<(), fs.Error | Cancelled>> {
  task.each(
    io,
    names,
    fn(inner, name) {                        // inner is an ImportIo
      let text = inner.input.read_string(name)?
      inner.log.info(f"read {name}")
      return inner.output.write_string(name, content: text)
    },
    limit: 4,
  )
}

let limited = ImportIo(
  input: io.fs.dir("in").read_only(),
  output: io.fs.dir("out").add_only(),
  log: io.log,
)
let results = import_all(limited, names)
```

1. **Parts.** Each part has one of the types in the table above, other than `Io`, `Group`, `TaskScope` and another capability type. Anything else is error capability-part-invalid. A part may have any field name except `scope` and the names of the methods in rule 4 (type-method-duplicate).
2. **Construction.** The constructor takes its parts by label. The caller must already hold each part, so a set never grants more than its maker had. All the parts belong to one scope, because a closure can’t capture a capability.
3. **Second-class.** A value of a capability type is a capability. The rules for second-class values hold for it, and reading a part, as in `io.log`, gives a capability under the same rules.
4. **Waiting is included.** Every capability type has `group`, `within`, `shielded`, `isolate`, `checkpoint` and `scope`, and works for channels and locks. Waiting for the program’s own tasks is not access to the outside world. Sleeping and timers need a `Clock` part.
5. **Tasks get what their parent passed.** `group`, `spawn`, `within`, `shielded`, `isolate`, `task.each`, `net.serve` and `http.serve` hand their body a value of the type they were called with. Its parts have the same limits and belong to the body’s own scope.
6. **`Io` is the largest.** It has every part and is built in. Nobody can construct one.
7. **`TaskScope` is the smallest.** It has no parts. A function that only uses channels or locks takes a `TaskScope`, and a caller with any of these types passes `io.scope`.

`main` may take a capability type in place of `Io` (section 3). That type is then the program’s permission list: no AGL code in the program can reach a capability that it leaves out. C code, and a program started through Proc, are outside that promise.

Adding a part to a capability type widens every function that takes it, with no edit to those functions. `agl api` therefore prints the parts on each `reaches` line, and `agl oracle-diff` lists the change (section 3). Keep each type small, and declare one for each job.

**Handles and resources.** `Sender`, `Receiver`, `Locked`, `Reply` and service handles are ordinary values. They can be stored and passed between tasks, and every operation on one takes a capability, so a pure function can hold one and cannot use it. A resource is different (section 10). It is the authority to act on the one thing it names, and its methods take no capability: `io.fs.open(path)` returns a reader, and `reader.read(max: n)` reads from that file. A function that is given a reader can read that one stream and nothing else, which is less authority than `Fs`. Because a resource carries authority, a function with a resource parameter is not pure, and `agl api` lists resource types on the `reaches` line.

**Why a channel operation takes a capability.** There are two reasons. A `Sender` or `Receiver` can be stored in plain data, so the capability at the call is what keeps a function that only holds one pure. And one channel is used in many places, each under its own deadline and cancellation. A channel cannot be wrapped to carry a scope, so the call supplies it: `inbox.recv(inner)` inside `io.within` follows that deadline, and `inbox.recv(io)` outside it does not. The user fixed this on 6 December 2026.

**Simulation and the real world.**

- `t.io` in a test is an `Io` backed by a virtual clock, an in-memory file system, a scripted network and a seeded scheduler. `t.simulated(seed: n)` builds another with a fixed seed. The functions of `std.testing`, which set up that simulated world, may be used only in test files (test-simulation-forbidden).
- `t.system()` gives the real `Io`. It is available only in integration test files (test-system-io-forbidden). `main` receives the real `Io` from the runtime.
- A `foreign fn` may be declared only in a package named under `[grants]` (foreign-grant-missing). It takes a Foreign capability, unless rule 4 below excuses it.

**Foreign functions.** A `foreign fn` binds a C function. Foreign code sits outside every guarantee in this specification, so it is off unless a human turns it on.

|  | Pure build, the default | Build with a foreign grant |
| --- | --- | --- |
| Foreign code | None outside the runtime | The C code of each granted package |
| Executable | One file. On Linux it is fully static. On macOS and Windows it links only the system libraries the platform requires | Static only when every C dependency is built from `sources` |
| Cross-compiling | Needs only the `agl` toolchain | Also needs a C compiler for the target |
| Guarantees | All of them | They stop at the boundary, as listed below |

1. **Off by default.** A package may declare foreign items only when the root manifest lists it under `[grants] foreign` (foreign-grant-missing). The manifest is a protected path, so a new grant appears in `agl oracle-diff`.
2. **Declaring.** The text after `=` is the C symbol, in a foreign fn and a foreign resource type alike. It must be a C identifier, a letter or underscore followed by letters, digits or underscores; an empty or other text is error foreign-symbol-invalid at the string. Parameters map to C arguments in order, labeled ones included.
3. **Building.** The binding package lists its C sources and libraries in its own manifest. Sources are compiled and linked statically.
4. **Calling.** A `foreign fn` takes a `Foreign` parameter. It is not passed to C. It records the authority the caller must hold, so a capability type with no `Foreign` part keeps C out of reach, and it moves the call onto a blocking thread. Two kinds of function may leave it out, and their calls run inline: one with a parameter of a foreign resource type, which is already the authority to act on that one thing, and one marked `@trusted_pure` (section 5). Any other `foreign fn` without it is error foreign-capability-missing. No other capability type may appear in the signature, because the compiler can’t hold C to less than everything.
5. **Testing.** The interpreter cannot call C, so foreign calls need the compiled backend and arrive in Phase 2. Under simulation a foreign call runs the stand-in registered with `testing.stand_in(io, target, with: replacement)`, and fails the test when none is registered. A stand-in makes a value of a foreign resource type with `testing.handle<R>(io)`. testing.handle is exempt from the type-argument rule for resources, as Option and Result are: testing.handle\<R>(io) is accepted for a foreign resource type R, and a type argument that holds one, such as List\<R>, is still resource-storage-forbidden. A stand-in for a function of type F that takes no Io may instead have type F with a leading Io parameter, and testing.stand\_in passes it the test's Io. A handle's abandon action runs the stand-in for its C function, at once when the value reaches the end of its scope, so a test sees its release in order. That stand-in is the one registered for the package's foreign fn bound to that C function whose one parameter has type R, lent or taken (the first declared, if there are several); its result is discarded. When it takes an Io as above, that Io belongs to the scope where the handle is released, not the test's root, so a wait in it in a cancelled scope returns Err(Cancelled) at once, as section 10 requires of an abandon action. With none registered the test fails, as a foreign call does. An integration test function runs compiled and calls the real function.

```text
# package zstd: agl.toml
[foreign]
sources = ["c/shim.c"]          # compiled and linked statically
link = ["zstd"]                 # libraries to link

// package zstd: src/raw.agl
foreign resource type Stream = "ZSTD_freeCStream"      // called to abandon one

foreign fn stream_new(native: Foreign) -> Option<Stream> = "ZSTD_createCStream"
@trusted_pure
foreign fn compress_bound(size: c.Size) -> c.Size = "ZSTD_compressBound"
@trusted_pure
foreign fn compress_into(out: mut Bytes; input: Bytes, level: Int32) -> Int = "agl_zstd_compress"
```

Only these types may appear in a foreign signature (foreign-signature-type-invalid), besides a Foreign parameter, which is not passed to C (rule 4):

| In the signature | C sees | Rule |
| --- | --- | --- |
| `Int8, Int16, Int32, Int, UInt8 to UInt64`, `c.Size` | The matching `<stdint.h>` type, or `size_t` | By value |
| `Float`32, Float, `Bool` | float, `double`, `bool` | By value |
| `Bytes`, `String` | `const uint8_t *data, size_t length` | Lent for the call. Not NUL-terminated. C must not keep the pointer |
| `c.Str` | `const char *` | NUL-terminated. Built with `c.Str.of(text)` |
| `mut Bytes` | `uint8_t *data, size_t *length` | On entry `*length` is the buffer's size. C writes at most that many bytes and stores the count it wrote |
| A `foreign resource type` | `void *` | Never null. Lent by default, and given away with `take`. The symbol in its declaration is called to abandon it |
| Result `Option<R>`, where `R` is a foreign resource type | `void *` | `NULL` is `None` |
| No result | `void` |  |

Records, sums, collections and function values do not cross. Structs, callbacks, variadic functions and `errno` are handled by a small C shim that the package ships.

| Guarantee | Inside foreign code |
| --- | --- |
| No ambient authority | Lost. C can do whatever the process can |
| Purity | Trusted and not checked, when the function is marked @trusted\_pure |
| Memory safety | Lost. A signature that does not match the C function is undefined behavior |
| Traps and isolation | A crash in C ends the process. No boundary can stop it |
| Cancellation and deadlines | A call in progress is not interrupted |
| Deterministic tests | Only through a stand-in |

`agl api` adds a `foreign` line to every public function that can reach foreign code, and `agl query foreign` lists each foreign function in the build and says which are marked @trusted\_pure.
