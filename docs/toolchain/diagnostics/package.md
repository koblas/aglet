<!-- Generated from the diagnostic registry by crates/agl-syntax/tests/docs_diagnostics.rs. Do not edit: run UPDATE_EXPECT=1 cargo test -p agl-syntax --test docs_diagnostics -->

# `package` diagnostics

The `package` area covers `agl.toml`, `agl.lock` and `api.agli`. It has 11 diagnostics. Each entry is the text `agl explain` prints. [Diagnostics](../diagnostics.md) explains names and areas.

## `package-handle-duplicate` { #package-handle-duplicate }

dependency handle declared twice

A handle under `[dependencies]` in `agl.toml` is the package's name for a dependency, and the first segment of its imports. It is unique in the manifest, so each handle names one dependency.

**Example.** `billing = { path = "../billing" }` and a second `billing = { path = "../billing2" }` under `[dependencies]`.

**Fix.** remove the repeat, or give the second dependency another handle.

**Look it up.** `agl explain package-handle-duplicate`

## `package-handle-invalid` { #package-handle-invalid }

dependency handle is reserved or malformed

A handle under `[dependencies]` in `agl.toml` is the package's name for a dependency, and the first segment of its imports. It is a lower-case name (`[a-z_][a-z0-9_]*`, not `_` and not a reserved word), and never `std` or the package's own name, since those segments already name the standard library and this package.

**Example.** `std = { path = "../mystd" }` under `[dependencies]`.

**Fix.** choose another handle, such as `my_std`, and import through it.

**Look it up.** `agl explain package-handle-invalid`

## `package-interface-stale` { #package-interface-stale }

`api.agli` differs from what `agl api` would write

Each module under `src/` has a committed `api.agli`, written by `agl api`: every `pub` item without its body, with its contracts and its derived `reaches`, `traps` and `foreign` lines. `agl api --check` reports a file that differs from what `agl api` would write. The file is a protected path, so a change to the public interface is visible in review.

**Example.** a function gained a parameter, or a function it calls gained an `assert`, and `api.agli` was not regenerated.

**Fix.** run `agl api`, then review and commit the change.

**Look it up.** `agl explain package-interface-stale`

## `package-interface-missing` { #package-interface-missing }

module has no `api.agli`

Each module under `src/` has a committed `api.agli`, written by `agl api`. `agl api --check` reports a module that has none.

**Example.** a new module `src/quotes` with no `api.agli` beside its files.

**Fix.** run `agl api`, then review and commit the new file.

**Look it up.** `agl explain package-interface-missing`

## `package-interface-misplaced` { #package-interface-misplaced }

`api.agli` in a directory that is not a module

An `api.agli` belongs beside the files of a module. `agl api --check` reports one left in a directory that is no longer a module.

**Example.** a module's files were moved or deleted, and its `api.agli` stayed behind.

**Fix.** delete the stale `api.agli`, or restore the module it described.

**Look it up.** `agl explain package-interface-misplaced`

## `package-dependency-invalid` { #package-dependency-invalid }

a dependency does not check

A build checks each dependency on its own, in its own directory, before the package that uses it. A dependency with any diagnostic in its own `agl.toml` or `src/` files does not load: the package reports it once, at the `[dependencies]` entry through which it is reached, naming the dependency, how many diagnostics it has and the first of them. The uses of its handle then check against nothing, so they give no second diagnostic. Formatting is not judged across packages.

**Example.** `billing = { path = "../billing" }` where `../billing/src/main.agl` has a type mismatch.

**Fix.** run `agl check` in the dependency's directory and fix what it reports.

**Look it up.** `agl explain package-dependency-invalid`

## `package-manifest-missing` { #package-manifest-missing }

no `agl.toml` at a dependency's `path`

A path dependency names a directory that holds a package: its `agl.toml` and `src/`. A `path` is relative to the directory of the manifest that writes it. When there is no `agl.toml` there, the package cannot be loaded: it is reported once, at the `[dependencies]` entry through which it is reached, and the uses of its handle check against nothing.

**Example.** `billing = { path = "../billing" }` with no `../billing/agl.toml`.

**Fix.** correct the `path`, or create the package there.

**Look it up.** `agl explain package-manifest-missing`

## `package-cycle-forbidden` { #package-cycle-forbidden }

packages depend on each other in a cycle

Packages form a graph without cycles: no package may reach itself through `[dependencies]`, the package being checked included. The cycle is reported once, at the `[dependencies]` entry through which it is reached, and no package on it loads.

**Example.** `app` depends on `billing = { path = "../billing" }`, and `billing` on `app = { path = "../app" }`.

**Fix.** move what both need into a third package that each depends on.

**Look it up.** `agl explain package-cycle-forbidden`

## `package-revision-duplicate` { #package-revision-duplicate }

two manifests ask for different revisions of one package

A build holds one revision of each package. Every manifest the build reads may ask for a git package at a `rev`; two `rev`s agree when one is a prefix of the other, as `4f2a9c1` and `4f2a9c1e6d`. When the `agl.toml` of the package being checked has an entry for it, that entry decides and the others are not compared; two such entries must agree with each other. Otherwise the first `rev` that disagrees with an earlier one is reported once, at the `[dependencies]` entry through which the manifest asking for it is reached, naming both manifests and both revisions. `agl.toml` is a protected file, so no fix is offered.

**Example.** `a` asks for `x = { git = "https://example.com/x.git", rev = "4f2a9c1" }` and `b` for the same `git` at `rev = "9e8d7c6"`.

**Fix.** add an entry for the package to the root's `[dependencies]` with the revision the build should use, or make the dependencies agree.

**Look it up.** `agl explain package-revision-duplicate`

## `package-name-missing` { #package-name-missing }

agl.toml has no `[package] name`

A package's `agl.toml` must have a `[package]` table whose `name` is a module name (`[a-z_][a-z0-9_]*`, not a reserved word, not `std`).

**Example.** an `agl.toml` with no `[package]` table.

**Fix.** add `[package]` with `name = "my_service"`.

**Look it up.** `agl explain package-name-missing`

## `package-manifest-invalid` { #package-manifest-invalid }

agl.toml is not valid TOML or has the wrong shape

A package's `agl.toml` is TOML with these top-level tables, each optional but `[package]`: `[package]`, whose `name` is a module name (`[a-z_][a-z0-9_]*`, not a reserved word, not `std`) and whose `version` and `edition` are strings; `[dependencies]`, one handle per package, each `{ path = "..." }` or `{ git = "...", rev = "..." }`; `[grants]`, whose `foreign` is a list of package names; `[protect]`, whose `paths` is a list of strings; `[foreign]`, whose `sources` lists the package's C files as paths of plain names joined by `/` and whose `link` lists library names, each plain name `[A-Za-z0-9_][A-Za-z0-9_.+-]*` and listed once; and the toolchain's `[bootstrap.limits]`, whose `calls`, `heap_mib`, `stack_mib` and `steps` are positive integers. Text that is not TOML, a table or value of the wrong shape, and any other top-level table are errors, reported at that value or table name, so a misspelled table is never ignored.

**Example.** `name = "my-service"`, `[grants]` then `foreign = "app"`, `[foreign]` then `link = ["-lzstd"]`, or a table named `[foriegn]`.

**Fix.** `name = "my_service"`, `foreign = ["app"]`, `link = ["zstd"]`, `[foreign]`: write the shape the message names.

**Look it up.** `agl explain package-manifest-invalid`
