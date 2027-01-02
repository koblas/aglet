# `agl run`

`agl run` checks the package in the current directory, then runs its
`pub fn main` in the interpreter with the real `Io`: the program prints to the
terminal and reads the real clock. Arguments after `--` reach `main` as its
`args`. The exit status is the program's. It writes no file and compiles
nothing: a native binary is the work of [`agl build`](build.md), which is not
built yet.

## Synopsis

```text
agl run [--json] [-- <ARGS>...]
```

## A run

```rust title="AGL"
module app

pub type NoName = | NoName

pub fn NoName.show(self) -> String { "no name given" }

impl Show for NoName

fn greeting(names: List<String>) -> Result<String, NoName> {
  let name = names.first().ok_or(NoName)?
  assert name != "nobody", "nobody is not a name"
  return Ok(f"hello, {name}")
}

pub fn main(io: Io, args: List<String>) -> Result<(), NoName | Cancelled> {
  let line = greeting(args)?
  return io.console.print(line)
}
```

<!-- agl: exit 0 -->
```text title="agl run -- Ada"
hello, Ada
```

`main` returned `Ok`, so the status is 0. Everything after `--` is passed to
the program untouched, flags included: `agl run -- --json` gives `main` the
argument `--json`. An argument before `--` is a usage error.

## When `main` returns `Err`

With no argument, `greeting` returns `Err(NoName)` and `main` passes it on.
`agl run` prints `error:`, the error through its `Show`, and the path the
error took through each `?`, on standard error:

<!-- agl: exit 1 -->
```text title="agl run"
error: no name given
  return trace:
    src/main.agl:10:14  ok_or
    src/main.agl:10:41  ?
    src/main.agl:16:28  ?
```

## When the program traps

A trap stops the program. `agl run` prints the place, the kind of trap and
the message, then the call stack, on standard error:

<!-- agl: exit 101 -->
```text title="agl run -- nobody"
src/main.agl:11:3: trap Assertion: nobody is not a name
  src/main.agl:11:3
  src/main.agl:16:14
  src/main.agl:15:1
```

## A package that does not check

`agl run` runs nothing when the package has a diagnostic: it prints the
diagnostics, as [`agl check`](check.md) does, and exits with status 1. The
`format` area is the exception: `agl run` reads a file in any layout and
never prints a `format` diagnostic.

<!-- agl: replace src/main.agl:11 `"nobody is not a name"` with `nobody` -->
<!-- agl: exit 1 -->
```text title="agl run -- Ada"
src/main.agl:11:28-11:34: error[syntax-token-unexpected] expected a string literal, found `nobody`
  docs: agl explain syntax-token-unexpected
```

## Arguments and flags

| Argument or flag | Does |
| --- | --- |
| `-- <ARGS>...` | The program's arguments, in order, as the `args` of `main`. The `--` is required before the first one |
| `--json` | Prints the diagnostics of a package that does not check as JSON objects. It does not change what the program prints, or the lines of an `Err` or a trap |

`agl run` takes no path: it runs the package in the current directory. The
root module must declare
`pub fn main(io: Io, args: List<String>) -> Result<(), E>`.

## Exit status

| Status | When |
| --- | --- |
| 0 | `main` returned `Ok` |
| 1 | `main` returned `Err`, or the package has a diagnostic and nothing ran |
| 2 | The current directory is not a package, the root module has no `pub fn main`, an argument is not valid, or the program reached something that is not built yet |
| 101 | The program trapped |

Status 1 has two causes. The output tells them apart: diagnostics are printed
on standard output in the diagnostic format, and a returned error on standard
error after `error:`.

## With `--json`

`--json` changes the diagnostics only. The package above, which does not
check:

<!-- agl: exit 1 -->
```text title="agl --json run -- Ada"
{"code":"syntax-token-unexpected","docs":"agl explain syntax-token-unexpected","fixes":[],"message":"expected a string literal, found `nobody`","related":[],"severity":"error","span":{"end":{"col":34,"line":11},"file":"src/main.agl","start":{"col":28,"line":11}}}
```

A program that runs prints what it prints, with or without the flag, and an
`Err` or a trap is reported in text. There is no JSON object for a run.

## Limits

The interpreter nests 50,000 calls and holds 512 MiB of heap; past either the
program traps with `StackOverflow` or `OutOfMemory`. A run has no step budget:
[Limits](index.md#limits).

## Not built yet

`agl run` is built for the console, the clock, `Fs`, `Net`, `Proc` and
`Rand`, which reads the operating system's entropy. `http.send`, `http.get` and
`http.serve` speak HTTP/1.1 over real sockets. `http.send` and `http.get` speak
TLS for `https` URLs and trust the system's certificates, or only those of
`SSL_CERT_FILE` and `SSL_CERT_DIR` when either is set; a program built with
`agl build` refuses `https` with `http.Error.Protocol` instead. The streaming `http` calls `fetch`, `upload` and
`serve_streams` are not built yet. A program that reaches one stops there with
status 2:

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
```text title="agl run"
src/main.agl:12:16: not built yet in the bootstrap interpreter: `http.fetch` (step 5)
```

Under [`agl test`](test.md) the `Io` is `t.io`, the simulated world; the
streaming calls are not built there either.

## See also

- [`agl test`](test.md) runs code against a simulated `Io`.
- [`agl build`](build.md) compiles a package to a program.
- [Errors and traps](../language/errors.md): `Result`, `?` and the trap kinds.
- [Capabilities](../language/capabilities.md): `Io` and what it holds.
- The specification, sections [3](../spec/03-modules-and-packages.md) and [14](../spec/14-toolchain.md).
