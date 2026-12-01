# 006: Packages, modules, imports and local names

**Implements:** DOC-SPEC 3 (module path, imports, variants, cycles), 7 ("Bindings and
assignment": shadowing, unused bindings), 1 (E0163), 14 (codes E0150–E0163, the name-based
foreign idioms E0021, E0023, E0025, E0029), 15 (build order step 2, first part; `check/` cases).
**Pitfalls:** IMP-14 (no shadowing for pattern bindings and closure parameters), IMP-26 (a local
cannot share a name with an imported module). **Picks up:** CHK-1 (E0163 only), CHK-2 (E0161 on
the guard's error name only), L-19 (E0021 and the name-based E0023/E0025/E0029 only).
**Status:** draft

## Scope

The first checker slice. A new crate, `agl-check`, takes a package in memory and reports:

| Code | Rule |
| --- | --- |
| E0150 | A file's `module` line must be the package name plus its directory under `src/` |
| E0152 | Variant names are unique within a module, across its files |
| E0153 | Two imports in one file with the same last segment |
| E0154 | The import graph of the package's modules is acyclic |
| E0160 | No binding reuses a visible name: local, parameter, module item or imported module (IMP-14, IMP-26) |
| E0161 | Unused local binding, with a safe fix; includes a `guard`'s error name |
| E0162 | Unused import, with a safe fix |
| E0163 | `{name}` in a plain literal where `name` is a visible value |
| E0021, E0023, E0025, E0029 | An unknown name that is a foreign idiom: `null` `nil` `undefined`; `range`; `this`; `print` `println` `console` |
| E0198 (provisional) | Import of a module that does not exist |
| E0199 (provisional) | Unknown lower-case name in an expression or as a qualifier |
| E0999 (provisional) | `agl.toml` unreadable, or `[package] name` missing or not a module name |

`agl check <dir>` runs the package check when `<dir>/agl.toml` exists; otherwise it keeps the
current per-file behaviour (syntax and E0010), so existing CLI tests and corpora are unchanged.

**Later slices** (each is a row in `docs/open-items.md`):

- **007 Items and visibility.** Upper-case names (types, variants, interfaces) resolve; members
  of an imported module (`quotes.quote`) exist and are `pub`; a variant from another module is
  named through it; duplicate items; redefining a prelude name; std module contents; E0170 and
  E0171 (CHK-2).
- **008 Types without generics** (DOC-SPEC 4 to 7). E0200, E0201 (CHK-1), E0210, E0109 with the
  `guard let` fix and E0111's inner pattern (CHK-2), constructor arity (P-9), E0310, E0311,
  E0320, E0330, E0331, E0400, E0910 (CHK-1), and the method-based idioms E0028 and E0040 (L-19).
- **009 Generics and interfaces.** E0220, E0230, E0231, E0240, E0250, E0350, E0351.
- **Flow checks** (build step 4): E0107, E0108, E0110, E0112 (CHK-2), E0410–E0441, E0500s.
- **`agl api`** (build step 8): the `deprecated` line in `api.agli` (CHK-2).

## Design

**Crate.** `crates/agl-check` depends on `agl-syntax` and on `toml` (with `serde`) for the
manifest. It does no I/O. The `agl` binary reads the files.

```rust
pub struct PackageSource { pub manifest: Vec<u8>, pub files: Vec<(String, Vec<u8>)> } // ("src/a/b.agl", bytes)
pub struct FileReport { pub file: SourceFile, pub diagnostics: Vec<Diagnostic> }   // sorted
pub fn check_package(src: PackageSource) -> Vec<FileReport>  // agl.toml first, then files by path
```

`Diagnostic` and `Span` stay single-file; each report owns its file's diagnostics, and
`SourceFile::name()` is the package-relative path, which is what `diagnostics.json` prints.
`related` is used only within one file. E0154 names the other modules of the cycle in its
message (decision N-12).

**Stages** in `check_package`:

1. **Load.** `load_source` each file; then `fmt::check_file` (syntax diagnostics, or E0010).
2. **Gate.** If the manifest is bad (E0999) or any file has a lexer or parser diagnostic, stop:
   the names pass does not run (N-1). E0010 does not stop it.
3. **Modules** (`modules.rs`). Group files by directory. Expected path = package name, then each
   directory segment. E0150 on the `ModPath` with a safe fix to the expected path; no fix when a
   segment is not `[a-z_][a-z0-9_]*`. Files are filed under their directory's module either way.
4. **Items** (`items.rs`). Per module, from every file: lower-case items (top-level `fn`, `let`
   constants, `foreign fn`) and upper-case constructors with their field counts (variants, record
   and newtype names). E0152 at each repeat of a variant name, in path-then-offset order.
5. **Imports** (`imports.rs`). Per file. Resolve each path: `std.<m>` against the DOC-SPEC 13 list
   (`string list math bytes time json task test fs net http proc service sql c`); a path starting
   with the package name against the module table; a path starting with a `[dependencies]` key is
   accepted unchecked; anything else is E0198. E0153 at the later of two imports with one last
   segment, with a safe fix that deletes it when the paths are equal. The earlier one binds.
6. **Scopes** (`scope.rs`). One walk per file, below.
7. **After the walk.** E0162 for each import that bound a name and was never used. Then cycles:
   Tarjan over the edges of used, resolved, package-internal imports; one E0154 per strongly
   connected component with an edge (a self-import is one), at the edge with the smallest
   (path, offset).

**The scope walk.** It follows `Tree::preorder` with an explicit stack of open nodes, so no
recursion. State: a stack of scopes (owner node, bindings), a `visible: HashMap<name, Vec<id>>`,
and a binding arena (`name`, span, kind, `used`, `errored`).

| Node | Scope effect |
| --- | --- |
| `FnDecl`, `LawDecl`, `Lambda`, `ForallStmt` | Push on enter. Parameters (`Param`, `LamParam`, `Binder` names, tuple `LamParam` patterns) activate at once as **parameters** |
| `Block` | Push on enter, pop on leave. A `ForStmt`/`WhileLetStmt` body first activates the loop pattern's names; a `guard`'s else block activates the error name |
| `MatchArm` | Push on enter; its pattern's names activate at once |
| `LetStmt`, `VarStmt` | Names activate on leave, into the enclosing scope |
| `GuardStmt` | Pattern names activate on leave, into the enclosing scope; not visible in the else block |

`FnSig` and `ForeignDecl` parameters have no body and bind nothing. A binding is a `BindPat`
name, a `VarStmt` name, an `IsPat` name, or a parameter.

**Activation** checks `visible`, then the module's lower-case items, then the file's imports.
A hit is E0160 at the new name, with `related` on the earlier binding when it is in the same
file; the new binding is marked `errored` and not added, so later uses resolve to the earlier
one and neither gets E0161 (one root cause). A clash with an import marks the import used.

**Uses.** A `NameExpr` with a `lower` token resolves innermost-out: binding (mark used), module
item, import (mark used), or, inside an `ensures` clause, `result` and `old`. Otherwise it is an
idiom code when the name is in the table above, else E0199. A qualifier (`lower` then `.`) in a
`PathType`, a `CtorPat` or an `FnPath` must be an import (mark used), else E0199. An assignment's
place is a `NameExpr`, so an assigned `var` counts as used (N-6).

**Pop.** Each binding of the scope that is not a parameter, not `errored` and not used gets
E0161:

| Binding | Safe fix |
| --- | --- |
| `let x = e`, `x` in a tuple pattern, loop or match pattern, guard pattern | `x` → `_` |
| Sole positional sub-pattern `V(x)` where `V` declares one field | `x` → `_` |
| Field shorthand `x` in `V(…)` where `V` declares two or more | `x` → `x: _` |
| `V(x)` where `V`'s field count is unknown (not in this package or the prelude) | none |
| `var x = e` | `var x` → `let _` |
| `else problem` | `problem` → `_` |
| `x is T` | none: there is no form that tests a type without binding (N-8) |

**E0163.** For each plain `StringLit` that is not a test name, bench name, foreign symbol,
`matching` pattern or literal pattern: scan its `string_part` text, skipping escapes, for
`{ident}` or `${ident}`. If `ident` resolves to a binding, parameter or module item, report one
E0163 per literal at the first such placeholder, and mark the bindings used. Two review fixes:
add `f` (dropping the `$` of each `${`), or escape each such `{` as `\{`.

## Errors and recovery

The pass runs only on a package that parses (N-1), so it never sees `Error` nodes. Lookups on the
tree use `get` and `Option`; a node of an unexpected shape is skipped. Cascades it must not
emit, each pinned by a rejecting case that expects exactly one diagnostic:

- E0160: no E0161 on either binding; no E0162 on a clashing import.
- E0153: no E0162 on the import that does not bind.
- E0198: no E0162 and no E0199 for its uses (the name still binds).
- E0163: no E0161 on the bindings it names.
- An unused import is not an edge, so a cycle through it is only E0162.
- A syntax error anywhere: no name diagnostics at all.

## Spec gaps

| ID | Question | Choice |
| --- | --- | --- |
| N-1 | Checking a package with syntax errors | Skip the names pass for the whole package, as F-16 skips formatting: a broken file's items are missing, so its siblings would get E0199 cascades |
| N-2 | No code for an unknown module or an unknown name | Provisional E0198 and E0199, from the top of the range (L-2). User ruling needed |
| N-3 | Manifest errors | Provisional E0999 on `agl.toml`. Only `[package] name` and the `[dependencies]` keys are read |
| N-4 | Are imports per file or per module? | Per file: each file lists what it uses, so E0153 and E0162 are judged per file |
| N-5 | Which parameters E0161 covers | None: function, lambda, law and `forall` parameters are part of a signature, and `_` is not a legal parameter name. Pattern bindings, `let`, `var`, `is` and the guard's error name are covered |
| N-6 | A `var` that is only assigned | Counts as used, so E0161's `var x` → `let _` fix stays safe |
| N-7 | A `_`-prefixed name | No exemption: INV-11 allows no way to silence a diagnostic, and `_` is the discard |
| N-8 | Unused `x is T` | E0161 with no fix. Spec gap: no pattern tests a type without binding. User ruling needed |
| N-9 | What E0163's `name` is | Exactly `{ident}` or `${ident}` with no spaces, where `ident` is a visible value (binding, parameter or module item). One diagnostic per literal |
| N-10 | Which parameters E0160 covers | Parameters of forms with a body. `FnSig` and `foreign fn` parameters bind nothing |
| N-11 | `std` and dependency imports | `std.<m>` is checked against DOC-SPEC 13's module list; a dependency's modules are not checked until packages load dependencies |
| N-12 | Cross-file related spans | `Diagnostic` stays single-file; E0154 names the cycle in its message |
| N-13 | E0154 placement | One per cycle, at the edge with the smallest (path, offset) |

## Conformance plan

Each case is a package: `agl.toml` (`name = "app"`), `src/…`, and `diagnostics.json` for a
rejecting case. The harness also applies every safe fix, re-checks, and requires that exactly
that diagnostic disappears. A sweep test runs the names pass over `conformance/examples/` and
expects nothing.

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/001-module-paths` | accepts | E0150: root and nested modules, two files in one module |
| `check/002-imports-used` | accepts | E0162: a use in an expression, type, pattern, `FnPath`, `f` placeholder; `std` and dependency imports |
| `check/003-scopes` | accepts | E0160: sibling blocks, match arms, loops, guard and else name scoping |
| `check/004-parameters-exempt` | accepts | N-5 |
| `check/005-plain-literal-braces` | accepts | E0163: unbound name, `\{x}`, `{3}`, `f` literal |
| `check/006-variants-per-module` | accepts | E0152 across modules |
| `check/007-ensures-result` | accepts | `result` and `old` in `ensures` |
| `check/101-module-path-mismatch` | rejects | E0150 with fix |
| `check/102-module-dir-not-a-name` | rejects | E0150 without fix |
| `check/103-duplicate-variant` | rejects | E0152 across files |
| `check/104-import-clash` | rejects | E0153 without fix, no E0162 |
| `check/105-duplicate-import` | rejects | E0153 with fix |
| `check/106-import-cycle` | rejects | E0154, N-13 |
| `check/107-import-self` | rejects | E0154 |
| `check/108-unused-import` | rejects | E0162 with fix |
| `check/109-cycle-through-unused-import` | rejects | E0162 only |
| `check/110-unknown-module` | rejects | E0198, no cascade |
| `check/111-shadow-local` | rejects | E0160, no E0161 |
| `check/112-shadow-parameter` | rejects | E0160 |
| `check/113-shadow-module-item` | rejects | E0160 |
| `check/114-shadow-imported-module` | rejects | IMP-26, no E0162 |
| `check/115-shadow-pattern-and-closure` | rejects | IMP-14 |
| `check/116-unused-let` | rejects | E0161 `_` fix, tuple pattern |
| `check/117-unused-var` | rejects | E0161 `let _` fix |
| `check/118-unused-ctor-bindings` | rejects | E0161 positional, shorthand and unknown-count fixes |
| `check/119-unused-guard-error-name` | rejects | E0161 on `else problem` (CHK-2) |
| `check/120-unused-is-binding` | rejects | N-8 |
| `check/121-placeholder-in-plain-literal` | rejects | E0163, no E0161 |
| `check/122-dollar-placeholder` | rejects | E0163 on `${x}` (L-26) |
| `check/123-unknown-name` | rejects | E0199 in an expression and as a qualifier |
| `check/124-foreign-idiom-names` | rejects | E0021, E0023, E0025, E0029 |
| `check/125-bad-manifest` | rejects | E0999 |
| `check/126-syntax-error-stops-names` | rejects | N-1 |
