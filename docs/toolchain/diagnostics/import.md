<!-- Generated from the diagnostic registry by crates/agl-syntax/tests/docs_diagnostics.rs. Do not edit: run UPDATE_EXPECT=1 cargo test -p agl-syntax --test docs_diagnostics -->

# `import` diagnostics

The `import` area covers imports, aliases and cycles. It has 9 diagnostics. Each entry is the text `agl explain` prints. [Diagnostics](../diagnostics.md) explains names and areas.

## `import-module-duplicate` { #import-module-duplicate }

module imported twice in one file

A file imports a module once, whatever the aliases. A second import of the same module binds nothing.

**Example.** `import app.item` and, later in the same file, `import app.item as it`.

**Fix.** remove the second import. When it is written exactly like the first, the fix is safe.

**Look it up.** `agl explain import-module-duplicate`

## `import-qualifier-duplicate` { #import-qualifier-duplicate }

import binds a qualifier already bound

An import binds one qualifier: its alias, or else the last segment of its path. Two imports of different modules in one file cannot bind the same one, and an import cannot bind the name of an item of its own module: either would give one name two module-level meanings.

**Example.** `import app.left.item` and `import app.right.item`; or `import std.math` in a module that declares `fn math()`.

**Fix.** give the import an alias, `import app.right.item as right_item`, or choose another alias if it already has one.

**Look it up.** `agl explain import-qualifier-duplicate`

## `import-cycle-forbidden` { #import-cycle-forbidden }

import cycle

The import graph of a package's modules is acyclic.

**Example.** `app.a` imports `app.b`, and `app.b` imports `app.a`.

**Fix.** move what both need into a third module that neither imports, or merge the two.

**Look it up.** `agl explain import-cycle-forbidden`

## `import-alias-redundant` { #import-alias-redundant }

alias on an import that does not clash

An alias is legal only where the plain import would clash: where another import of the same file ends in the same segment. Otherwise the module is written by its last segment everywhere.

**Example.** `import std.string as s` with no other import ending in `string`.

**Fix.** remove the alias and write `string.` at each use (safe).

**Look it up.** `agl explain import-alias-redundant`

## `import-alias-ambiguous` { #import-alias-ambiguous }

one alias names two modules

Across a package, an alias names at most one module, so an alias reads the same in every file that uses it.

**Example.** `import left.item as it` in one file and `import right.item as it` in another.

**Fix.** choose another alias for one of the modules (no automatic fix).

**Look it up.** `agl explain import-alias-ambiguous`

## `import-alias-duplicate` { #import-alias-duplicate }

one module imported under two aliases

Across a package, a module has at most one alias, so it reads the same in every file that uses it. A plain qualifier, the module's last segment, is settled per file.

**Example.** `import ledger.client as ledger_client` in one file and `import ledger.client as lc` in another.

**Fix.** use the existing alias, `ledger_client` (safe when the name is free in the file).

**Look it up.** `agl explain import-alias-duplicate`

## `import-item-forbidden` { #import-item-forbidden }

import path names an item, not a module

An import names a module. A path that names an item of a module, such as a function or a type, binds nothing.

**Example.** `import std.string.join`, where `join` is a function of `std.string`.

**Fix.** import the module, `import std.string`, and write `string.join`.

**Look it up.** `agl explain import-item-forbidden`

## `import-name-unused` { #import-name-unused }

unused import

An import whose module is never used is an error.

**Example.** `import std.math` in a file that never writes `math.`.

**Fix.** remove the import (safe).

**Look it up.** `agl explain import-name-unused`

## `import-module-unknown` { #import-module-unknown }

import of a module that does not exist

The first segment of an import decides where it comes from: `std` is the standard library, the package's own name is this package (then its directory under `src/`), and any other first segment must be a handle declared under `[dependencies]` in `agl.toml`. The message lists the declared handles.

**Example.** `import app.qoutes` where the directory is `src/quotes/`; `import ledgr.accounts` where the handle is `ledger`.

**Fix.** correct the path, or add the module or the dependency.

**Look it up.** `agl explain import-module-unknown`
