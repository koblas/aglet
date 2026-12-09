# Modules and packages

A package is a directory with an `agl.toml`, and a module is a directory of
`.agl` files under its `src/`. An item is private to its module unless it is
marked `pub`. A file reaches another module with `import`, and then writes
every item of that module as `qualifier.item`.

## The problem

A reader who meets a bare name `parse` in a file has to find out where it
came from. In Python it may come from `from x import *`, in Rust from a glob
`use`, in Go from a dot import. Two spellings of one import, a selective one
and a qualified one, make the same code read differently from file to file.
A source file that names a URL or a version, as a Go import path does, lets a
dependency change without the manifest changing.

AGL has one import form. It binds one qualifier, and every use of the other
module carries it. The cost is longer names at each use: `geometry.cells`,
never `cells`.

## The form

A module is named by the package name followed by its directory path under
`src/`. Every file in the directory starts with the same `module` line, and
the files share one namespace.

```text title="The package"
app/
  agl.toml
  src/
    main.agl            module app
    geometry/
      grid.agl          module app.geometry
```

`src/geometry/grid.agl`:

<!-- agl: new -->
<!-- agl: file src/geometry/grid.agl -->
```rust title="AGL"
module app.geometry

pub type Size = { width: Int, height: Int }

pub fn cells(size: Size) -> Int {
  size.width * size.height
}

fn border(size: Size) -> Int {
  2 * (size.width + size.height)
}

pub fn fence(size: Size) -> Int {
  border(size) + 4
}
```

`src/main.agl`:

```rust title="AGL"
module app

import app.geometry

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let board = geometry.Size(width: 8, height: 8)
  io.console.print(f"{geometry.cells(board)} cells, {geometry.fence(board)} posts")?
  return Ok(())
}
```

<!-- agl: save geometry -->

```text title="agl run"
64 cells, 36 posts
```

`import app.geometry` binds the qualifier `geometry`, the last segment of the
path. A function, a type, a variant and a constant of the other module are
all written through it: `geometry.cells(board)`, `geometry.Size`. `border` is
not marked `pub`, so only the files of `app.geometry` can call it.

The prelude needs no import: `Int`, `String`, `List`, `Option`, `Result`,
`Io` and the other built-in names are in scope everywhere and cannot be
redefined (`name-prelude-redefinition-forbidden`).

The entry point is `pub fn main(io: Io, args: List<String>) -> Result<(), E>`
in the root module, where `E` implements `Show`.

## The manifest

`agl.toml` names the package and declares everything a source file may
import from outside it.

<!-- agl: new shop -->
```toml title="agl.toml"
[package]
name = "shop"
version = "0.1.0"
edition = "2027"

[dependencies]
pay = { path = "../billing" }
```

| Table | Holds |
| --- | --- |
| `[package]` | `name`, `version` and `edition` |
| `[dependencies]` | One line per dependency: `handle = { path = "…" }`, or `{ git = "…", rev = "…" }` |
| `[grants]` | `foreign`, the handles of the packages allowed to declare foreign functions |
| `[protect]` | `paths`, the files whose changes a review must see |

A table the specification does not define is `package-manifest-invalid`, and
the message names the closest known table.

## Where an import comes from

The first segment of an import path decides, and there are three cases.

| First segment | Names | Example |
| --- | --- | --- |
| `std` | The standard library | `import std.time` |
| The package's own name | A module of this package | `import app.geometry` |
| A handle from `[dependencies]` | A module of that dependency | `import pay` |

A handle is the consumer's name for a dependency. It need not match the name
the dependency gives itself: the package below calls itself `billing`, and
`shop` imports it as `pay`. A source file never names a location or a
version, so adding a dependency always changes the manifest. A package can
import only what its own manifest declares: the dependencies of a dependency
are not visible to it.

`billing/` is the directory beside `shop/`. Its manifest names the package
`billing`:

<!-- agl: file ../billing/agl.toml -->
```toml title="billing/agl.toml"
[package]
name = "billing"
version = "0.1.0"
edition = "2027"
```

`billing/src/money.agl`:

<!-- agl: file ../billing/src/money.agl -->
```rust title="AGL"
module billing

pub type Money = new Int

pub fn total(prices: List<Int>) -> Money {
  Money(prices.fold(0, fn(sum, price) { sum + price }))
}
```

`shop` has two modules of its own, each a directory with one file.
`shop/src/orders/client/name.agl`:

<!-- agl: file src/orders/client/name.agl -->
```rust title="AGL"
module shop.orders.client

pub fn name() -> String { "orders" }
```

`shop/src/billing/client/name.agl`:

<!-- agl: file src/billing/client/name.agl -->
```rust title="AGL"
module shop.billing.client

pub fn name() -> String { "billing" }
```

`shop/src/main.agl`:

```rust title="AGL"
module shop

import pay
import shop.billing.client as billing_client
import shop.orders.client

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let due = pay.total([250, 120])
  io.console.print(f"{client.name()} owes {billing_client.name()} {due.value}")?
  return Ok(())
}
```

```text title="agl run"
orders owes billing 370
```

<!-- agl: save shop -->

## Aliases

`shop` has two modules whose last segment is `client`:
`shop.orders.client` and `shop.billing.client`. Importing both would bind
`client` twice, so one of them takes an alias with `as`.

An alias is legal only where the plain import would clash. Across a package
a module has at most one alias, and an alias names at most one module, so an
alias reads the same in every file that uses it. There are no selective
imports and no wildcard imports.

## `pub` and `pub opaque`

| Declaration | Other modules can |
| --- | --- |
| `type Size = …`, `fn border(…)` | Not name it |
| `pub fn cells(…)` | Call it |
| `pub type Size = { … }` | Name it, build it and read its fields |
| `pub opaque type Size = { … }` | Name it and pass it, but not build it or read its fields |

A `pub opaque type` exports its name and keeps its constructor and fields in
its home module, so only that module makes values of the type. With `Size`
declared `pub opaque type Size = { width: Int, height: Int }` in `grid.agl`:

<!-- agl: restore geometry -->
<!-- agl: replace src/geometry/grid.agl:3 `pub type` with `pub opaque type` -->
<!-- agl: file src/main.agl -->
```rust title="AGL, rejected"
module app

import app.geometry

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let board = geometry.Size(width: 8, height: 8)
  io.console.print(f"{geometry.cells(board)} cells")?
  return Ok(())
}
```

```text title="agl check"
src/main.agl:6:15-6:28: error[name-constructor-private] `geometry.Size` cannot be used here: module `app.geometry` does not export the constructor, because its type is private or `pub opaque`
  docs: agl explain name-constructor-private
```

The home module exports a function that builds one, such as
`pub fn square(side: Int) -> Size`, and `main` calls `geometry.square(8)`.

## The interface file

`agl api` writes one `api.agli` per module. It lists every `pub` item as a
declaration with no body, sorted by name, types before functions, with its
contracts and error sets. A function that takes a capability or a resource
gets a `reaches` line.

<!-- agl: restore geometry -->
```text title="agl api"
wrote src/api.agli
wrote src/geometry/api.agli
```

```text title="src/geometry/api.agli"
module app.geometry

pub type Size = { width: Int, height: Int }

pub fn cells(size: Size) -> Int

pub fn fence(size: Size) -> Int
```

```text title="src/api.agli"
module app

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled>
  reaches Io
```

The file is committed, so a change to a module's public interface shows in
review as a change to one small file. Editing a body never changes it.
`agl api --check` writes nothing and reports each file that no longer
matches. After a `pub fn perimeter` is added to `grid.agl`:

<!-- agl: insert src/geometry/grid.agl:end

pub fn perimeter(size: Size) -> Int {
  2 * (size.width + size.height)
}
-->
<!-- agl: exit 1 -->
```text title="agl api --check"
src/geometry/api.agli:8:1-8:1: error[package-interface-stale] `src/geometry/api.agli` is stale: it no longer matches the module's public interface
  fix (safe): run `agl api`
    1:1-8:1 -> "module app.geometry\n\npub type Size = { width: Int, height: Int }\n\npub fn cells(size: Size) -> Int\n\npub fn fence(size: Size) -> Int\n\npub fn perimeter(size: Size) -> Int\n"
  docs: agl explain package-interface-stale
```

`agl api --diff <rev>` labels the change since a git revision as `major`,
`minor` or `patch`. The three forms are on [`agl api`](../toolchain/api.md).

## What the compiler rejects

### A private item used from another module

<!-- agl: restore geometry -->
<!-- agl: file src/main.agl -->
```rust title="AGL, rejected"
module app

import app.geometry

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let board = geometry.Size(width: 8, height: 8)
  io.console.print(f"{geometry.border(board)} posts")?
  return Ok(())
}
```

```text title="agl check"
src/main.agl:7:23-7:38: error[name-member-private] `geometry.border` is private to module `app.geometry`; mark the function `pub` there to use it here
  docs: agl explain name-member-private
```

Mark `border` `pub` in `grid.agl`, or call a function the module already
exports.

### A private type in a `pub` signature

```rust title="AGL, rejected"
module app

type Size = { width: Int, height: Int }

pub fn cells(size: Size) -> Int {
  size.width * size.height
}
```

```text title="agl check"
src/main.agl:5:20-5:24: error[name-private-type-exposed] type `Size` is private to this module, but function `cells` is `pub` and shows it to modules that cannot name it: mark `Size` `pub`, or make function `cells` private
  related 3:6-3:10: `Size` is declared here
  docs: agl explain name-private-type-exposed
```

A `pub` function with a private type in its signature could be seen by
another module and never called: that module cannot name the type to build an
argument or hold the result. Mark `Size` `pub`, or `pub opaque` to keep its
fields private, or make `cells` private.

### An import that is not `std`, this package or a handle

<!-- agl: restore shop -->
<!-- agl: file src/main.agl -->
```rust title="AGL, rejected"
module shop

import billing

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let due = billing.total([250, 120])
  io.console.print(f"{due.value}")?
  return Ok(())
}
```

```text title="agl check"
src/main.agl:3:8-3:15: error[import-module-unknown] no module `billing`: `billing` is not `std`, this package (`shop`), or a dependency handle; agl.toml declares `pay`
  docs: agl explain import-module-unknown
```

The manifest of `shop` declares the dependency under the handle `pay`. The
import uses the handle, not the name the package gives itself.

### A `module` line that disagrees with the directory

A file in `src/geometry/` that starts with `module app.grid`:

<!-- agl: restore geometry -->
<!-- agl: replace src/geometry/grid.agl:1 `app.geometry` with `app.grid` -->
<!-- agl: exit 1 -->
```text title="agl check"
src/geometry/grid.agl:1:8-1:16: error[name-module-line-mismatch] a file in `src/geometry/` belongs to module `app.geometry`, not `app.grid`
  fix (safe): write `module app.geometry`
    1:8-1:16 -> "app.geometry"
  docs: agl explain name-module-line-mismatch
```

`agl fix` rewrites the line. The directory decides the module, never the
file name.

### A dotted qualifier, or an alias with no clash

<!-- agl: restore geometry -->
<!-- agl: file src/main.agl -->
```rust title="AGL, rejected"
module app

import app.geometry as geo

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let board = geo.Size(width: 8, height: 8)
  io.console.print(f"{app.geometry.cells(board)} cells")?
  return Ok(())
}
```

```text title="agl check"
src/main.agl:3:24-3:27: error[import-alias-redundant] no other import of this file binds `geometry`, so `app.geometry` needs no alias
  docs: agl explain import-alias-redundant
src/main.agl:7:23-7:35: error[name-qualifier-invalid] a qualifier is one name: `app.geometry` is imported as `geo`, so write `geo.cells`
  fix (safe): write `geo`
    7:23-7:35 -> "geo"
  docs: agl explain name-qualifier-invalid
```

Remove `as geo` and write `geometry.cells(board)`: a qualifier is always one
name.

## Coming from another language

| Language | Import | Use | Public |
| --- | --- | --- | --- |
| AGL | `import app.geometry` | `geometry.cells(b)` | `pub fn cells` |
| Go | `import "example.com/app/geometry"` | `geometry.Cells(b)` | A capital first letter |
| Rust | `use crate::geometry;` or `use crate::geometry::cells;` | `geometry::cells(b)` or `cells(b)` | `pub fn cells` |
| Python | `import app.geometry` or `from app.geometry import cells` | `app.geometry.cells(b)` or `cells(b)` | Everything; `_name` by convention |
| TypeScript | `import { cells } from "./geometry"` | `cells(b)` | `export function cells` |

The qualifier at every use follows Go. A module is a directory, as a Go
package is, and not a file, as in Rust, Python and TypeScript. Unlike Go, the
import path holds no location: the manifest does. `from x import y` and
`use x::*` are `foreign-from-import`, and the diagnostic names `import x`. An
import with braces, such as `import std.time.{ms, minutes}`, is
`syntax-token-unexpected`, which expects a module name.

## Not built yet

- A `git` dependency is not fetched. The manifest accepts the entry, and
  `agl check` does not check the uses of a module imported through it.
- `agl lock`, the `agl.lock` file and its diagnostics are not built yet.
- `agl oracle-diff`, which reports changes to the `[protect]` paths, is not
  built yet.

## Look it up

- `agl explain name-member-private`, `name-private-type-exposed`,
  `import-module-unknown`, `name-module-line-mismatch`,
  `name-qualifier-invalid` and `import-alias-redundant` print each rule shown
  above.
- The rest of the `import` area: `import-module-duplicate`,
  `import-qualifier-duplicate`, `import-cycle-forbidden`,
  `import-alias-ambiguous`, `import-alias-duplicate`, `import-item-forbidden`
  and `import-name-unused`. The `package` area: `package-manifest-missing`,
  `package-manifest-invalid`, `package-name-missing`,
  `package-handle-duplicate`, `package-handle-invalid`,
  `package-dependency-invalid`, `package-cycle-forbidden`,
  `package-revision-duplicate`, `package-interface-stale`,
  `package-interface-missing` and `package-interface-misplaced`. Visibility:
  `name-constructor-private`, `name-opaque-fields-private` and
  `name-interface-private`.
  [`import` diagnostics](../toolchain/diagnostics/import.md),
  [`package` diagnostics](../toolchain/diagnostics/package.md) and
  [`name` diagnostics](../toolchain/diagnostics/name.md) list each area.
- The [specification](https://claude.ai/artifact/TJxeMXqixYmDNkVNbEWp76),
  section 3, defines module paths, imports, handles, visibility, the prelude
  and the interface file format.
- [Tests](tests.md) covers `_test.agl` files and the modules under `spec/`.
  [Types](types.md) covers `opaque` and newtypes.
