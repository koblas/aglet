# A tour of AGL

The tour is thirteen short lessons. Each one introduces one idea, shows one
complete program with the output `agl` prints for it, and then asks you to
make one change and read what `agl` says. Most of the changes are mistakes
on purpose, because AGL's diagnostics are part of the language: each one
names its rule and many carry a fix.

## Who it is for

The tour is for a programmer who already knows another language, such as
Go, Rust, TypeScript or Python, and wants to read and write AGL. It does not
teach programming. Several lessons name the habit from another language that
a rule answers.

If you would sooner read many small programs than follow one path, you
start at [AGL by Example](../by-example/index.md).

## What you need

You need the `agl` command. aglet is not published as a package: you build
it from source, and [devenv](https://devenv.sh) supplies the pinned Rust
toolchain.

```bash
git clone https://github.com/koblas/aglet && cd aglet
direnv allow            # or: devenv shell
agl --version
```

Each lesson's program is a package: a directory with an `agl.toml` file and
a `src/main.agl` file. [Hello, world](01-hello.md) sets the package up, and
every later lesson replaces `src/main.agl` in the same directory.

aglet is a bootstrap compiler, and it runs programs in an interpreter. Every
program and every line of output in the tour comes from running `agl`.

## Lessons

1. [Hello, world](01-hello.md): a package, `agl.toml`, `main` and `agl run`.
2. [Values](02-values.md): `let`, `var`, the basic types and f-strings.
3. [Functions](03-functions.md): signatures, labelled parameters and
   `return`.
4. [Records](04-records.md): record types, building a record and updating
   one.
5. [Sum types](05-sum-types.md): variants, `match` and exhaustiveness.
6. [Option and Result](06-option-result.md): absence and failure as values,
   `?` and `guard let`.
7. [Loops](07-loops.md): `for` over a list and over a range.
8. [Capabilities](08-capabilities.md): `Io`, `Console`, `Clock` and pure
   functions.
9. [Tests](09-tests.md): `_test.agl` files, `agl test` and `t.equal`.
10. [Contracts](10-contracts.md): refinement types, `requires` and
    `ensures`.
11. [Tasks](11-tasks.md): `io.group`, `spawn` and `join`, and a call that
    waits as a plain call.
12. [Select](12-select.md): a channel, `select` and a timer as an arm.
13. [Where to go next](13-next.md): the language pages, the toolchain and
    the comparison with Go and Rust.
