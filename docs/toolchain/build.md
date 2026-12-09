# `agl build`

`agl build` compiles a package to native code. It is not built yet: the
command is in the binary, takes its flag, and does nothing but say so. A
program is run today by [`agl run`](run.md), in the interpreter.

## Synopsis

```text
agl build [--json] [--release]
```

## Not built yet

<!-- agl: new -->
<!-- agl: exit 2 -->
```text title="agl build"
agl: this command is not implemented yet in the bootstrap compiler
```

The line is printed on standard error. `agl build` reads no file before it
prints it, so the answer is the same inside a package and outside one, and for
a package that does not check.

The specification has `agl build` compile through LLVM, in the second phase of
the language ([the specification, section 14](https://claude.ai/artifact/TJxeMXqixYmDNkVNbEWp76)).
In aglet, `agl build --help` and [Status](../status.md) name a Rust backend
for that phase. Neither backend is built.

## Arguments and flags

| Argument or flag | Does |
| --- | --- |
| `--release` | Accepted, and does nothing: the command stops with the same line |
| `--json` | Accepted, and does nothing: the line is printed as text |

<!-- agl: exit 2 -->
```text title="agl --json build --release"
agl: this command is not implemented yet in the bootstrap compiler
```

## Exit status

| Status | When |
| --- | --- |
| 2 | Always |

## See also

- [`agl run`](run.md) runs `main` in the interpreter.
- [`agl check`](check.md) is the whole of what aglet verifies before a run.
- [Status](../status.md): what is built and in what order.
