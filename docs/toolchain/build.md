# `agl build`

`agl build` checks a package as `agl run` does, then compiles `main` and the
functions it calls to one native executable through LLVM. The executable prints,
traps and exits as `agl run` does on the same package. `--release`
[leaves some checks out](#what-a-release-leaves-out). In every build two things
are not defined, and the executable and `agl run` may differ in them:

- the order in which [tasks run](../language/concurrency.md#what-runs-today);
- which keys a `SortedMap`, `SortedSet` or `Heap` compares. Only a `cmp` that
  breaks the laws of `Ord`, or that traps for some keys, can tell.

Only part of the language compiles yet; a program that uses the rest is
refused before anything is written.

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
error, then exit status 101. On its way out the trap releases what every frame
holds and abandons each live resource, as a `?` exit does.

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
| `Int` and the sized integer types, with every overflow, division and shift check | `Group.lines` and `Group.chunks`, and a resource passed across tasks |
| `Bool`, `Char`, `Float`, `Float32`, `()`, records, tuples, sums, recursive sums and error unions | The streaming `http` calls `fetch`, `upload` and `serve_streams`, which `agl run` does not build yet either |
| `match`, `if`, `while`, `for` over a range, a list or a `Seq`, `break`, `continue`, `return` | |
| Generic functions and types, one copy per set of type arguments | |
| `List`, `Map`, `Set` and `Seq`, with their members; `collections.Slots`, `Deque`, `Heap`, `Lru`, `SortedMap` and `SortedSet`; closures and function values | A `todo` in a function that `main` can reach |
| `requires` and `ensures`, `?` and the return trace | |
| `io.console.print`, `String`, `Char` and `Bytes` members, `f` strings, module-level `let` | Foreign functions |
| Resource types and `defer`, with abandon actions on `?` exits and traps | `std.time` members other than `ms`, `since`, `to_ms`, comparison and `Duration` arithmetic and printing |
| `Env.get`, `Env.platform`, `Clock.now`, `Clock.sleep`, `Clock.after` and every `Log` method | |
| `Rand`, `rand.Secure` and `rand.Seeded`; under the real `Io` they read the operating system's entropy | |
| `http.send`, `http.get` and `http.serve` over HTTP/1.1 | `https` URLs: a built program's `http.send` and `http.get` return `http.Error.Protocol("https is not supported")`, where `agl run` speaks TLS |
| Tasks and groups, channels, `select`, `Locked` and `par_map` | |
| `within`, `shielded`, `isolate` and `task.each` | `task.each` whose body is typed `Never` |

A refused program stops the build with one line naming what does not compile:

```rust title="AGL"
module app

import std.http

fn reach(n: NetConnect) -> Int {
  let req = http.Request(
    method: http.Get,
    url: "http://localhost:8080/",
    headers: [],
    body: "".to_bytes(),
  )
  return match http.fetch(n, req) {
    Ok((_, body)) => {
      body.close()
      1
    },
    Err(e) => -f"{e}".len(),
  }
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(f"{reach(io.net.connect_only())}")?
  return Ok(())
}
```

<!-- agl: exit 2 -->
```text title="agl build"
agl: src/main.agl:12:16: not built yet in the bootstrap interpreter: `http.fetch` (step 5) is not compiled yet
```

`agl run` refuses this one too: the streaming `http` calls `fetch`, `upload` and `serve_streams` are not built in any mode yet.

## Arguments and flags

| Argument or flag | Does |
| --- | --- |
| `-o <path>`, `--output <path>` | Writes the executable to `<path>` instead of `target/<package name>` |
| `--release` | Optimises the program further, leaves out the checks of [private clauses](#what-a-release-leaves-out), and rejects a package with a `todo` left in it |
| `--json` | Prints the diagnostics of a package that does not check, or that `--release` rejects, as JSON |

`agl build` runs `clang` to compile and link. Set `AGL_CLANG` to use another
one. A plain build is optimised at clang's `-O1`, and `--release` at `-O2`
without jump threading, which slows some programs down; no flag gives another
level. The level changes how fast a program runs, not what it prints or how it
traps. Both write to the same place, so a release replaces the plain build before
it.

## What is kept between builds

A program under 512 KiB in the form given to clang, some 1,000 lines of AGL, is
compiled whole at each build. A longer one has at least a part for each module,
compiled side by side. `agl build` keeps what clang made of each part, outside
the package, and uses it again where nothing changed: an edit in one function
compiles the parts that hold that function or inline it. A plain build and a release keep their own
parts.

What is kept changes how long a build takes, never the program it gives. It goes
in `objects` in the directory where `agl check` [keeps its
results](check.md#what-is-kept-between-runs), and `AGL_CACHE_DIR` set and empty
keeps nothing. Deleting it is safe. A part that no build used for 7 days is
removed, and the oldest go first when all of them take over 512 MiB.

## What a release leaves out

The clauses of private functions and records are checks a package makes of
itself. A release leaves them out, and with them the `ensures` of every function.

| Check | Plain build | `--release` |
| --- | --- | --- |
| `requires` of a `pub` function | Yes | Yes |
| `requires` of any other function | Yes | No |
| `ensures` of a function, `pub` or not | Yes | No |
| `ensures` of a `pub` record, an `opaque` one included | Yes | Yes |
| `ensures` of any other record | Yes | Only when `json.decode` reads one |
| Overflow, `assert`, refinements, the `calls` limit and what the standard library requires | Yes | Yes |
| Each task released every value it made ([Memory](#memory)) | Yes | No |

The word on the declaration decides, in the package and in its dependencies: a
`pub` function keeps its check even when no other package can reach it.

```rust title="AGL"
module app

fn half(n: Int) -> Int
  requires n % 2 == 0
{
  n / 2
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(f"{half(args.len() + 5)}")?
  return Ok(())
}
```

<!-- agl: exit 0 -->
```text title="agl build"
```

```text title="./target/app"
src/main.agl:10:23: trap Contract: `requires n % 2 == 0` is false; n = 5
  src/main.agl:10:23
  src/main.agl:10:23
  src/main.agl:9:1
```

<!-- agl: exit 0 -->
```text title="agl build --release"
```

```text title="./target/app"
2
```

A clause that is left out is not worked out at all: one that would trap by itself
does not, and what it calls takes nothing from the `calls` limit. The gain is a
program that does less work. The cost is that a mistake inside the package goes on
unseen in a release. A condition that must stop the program in every build belongs
in the `requires` of a `pub` function, or in the body, as an `if` that returns an
`Err`.

A constant is worked out when the package is checked, with every clause, so
`--release` rejects each constant that `agl check` rejects.

## A `todo` in a release

`--release` rejects every `todo` in the package's files: also one that `main`
never reaches, one in a test and one in a doc comment's example. A `todo` in a
dependency's files is not looked for.

```rust title="AGL"
module app

fn discount(total: Int) -> Int {
  if total < 100 {
    return 0
  }
  todo
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print("no discounts yet")?
  return Ok(())
}
```

<!-- agl: exit 1 -->
```text title="agl build --release"
src/main.agl:7:3-7:7: error[call-release-todo-forbidden] `agl build --release` rejects a `todo`; write the code it stands for
  docs: agl explain call-release-todo-forbidden
```

A plain build of the same package succeeds, as `main` never calls `discount`:

<!-- agl: exit 0 -->
```text title="agl build"
```

## Exit status

| Status | When |
| --- | --- |
| 0 | The executable was written |
| 1 | The package has diagnostics, or `--release` found a `todo` |
| 2 | No `pub fn main`, something that does not compile yet, or `clang` failed |

The executable itself exits 0 when `main` returns `Ok`, 1 when it returns
`Err` and 101 on a trap. A trap `StackOverflow` comes at the package's `calls`
limit, as in `agl run`. If the native stack runs out first, the executable
prints `agl: stack overflow: the program ran out of native stack` and exits
101.

## Cores

The executable runs its tasks, and the items of a `par_map`, on every core it may
use. Set `AGL_WORKERS` in its environment, from 1 to 256, for another number of
threads: `AGL_WORKERS=1 ./target/app` keeps it on one.
[Cores](../language/concurrency.md#cores) says how the number is found and what
running on several changes.

## Memory

A compiled program counts references to each list, map, set, string and
closure, and frees one when its last owner goes: at the end of the owner's
scope, or after its last use. A change to a value with one owner is made in
place, so `xs.push(x)` in a loop takes amortized constant time. A shared value
is copied once, on its next change.

Small values, up to 512 bytes each, share pages that the program manages itself,
so making and freeing one is cheap. It keeps up to 16 MiB of 256 KiB pages it no
longer uses. Of each further one it gives the memory back to the system, except
the first 4 KiB (16 KiB on macOS).

The `heap_mib` limit applies in full to `agl run`, `agl test` and the
constants of `agl check`. A compiled program counts only its tasks against it:
each live spawned task is charged 20 KiB, and a spawn past the limit raises
`OutOfMemory` in the spawning task, so the default 512 MiB holds about 26,000
tasks. Its values have no limit, and the items of a `par_map` that run at once
[add up](../language/concurrency.md#cores): when an allocation fails, it prints
`agl: out of memory` and exits 101.

The executable of a plain build checks its own memory: when a task ends, every
value the task made must have been released, once. A wrong count is a mistake in
aglet, not in the program. The executable then prints a line that starts with
`agl: count error` and exits with status 3. The check costs time and memory in a
program that makes many values, and a release does without it.

## Not built yet

- A heap limit on a compiled program's values (tasks are counted).
- A program is not yet one static file: on Linux it links against the C library.

## See also

- [`agl run`](run.md) runs `main` in the interpreter.
- [`agl check`](check.md) is the whole of what aglet verifies before a build.
- [Status](../status.md): what is built and in what order.
