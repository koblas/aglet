# 006: Packages, modules, imports and local names

**Implements:** DOC-SPEC 3 (module path, imports, variants, cycles), 7 ("Bindings and
assignment": shadowing, unused bindings), 1 (E0163), 14 (codes E0150–E0163 and the name-based
foreign idioms), 15 (build order step 2, first part; `check/` cases).
**Pitfalls:** IMP-14 (no shadowing for pattern bindings and closure parameters), IMP-26 (a local
cannot share a name with an imported module). **Picks up:** CHK-1 (E0163 only), CHK-2 (E0161 on
the guard's error name only), L-19 (the name-based idioms only).
**Status:** built

## Scope

The first checker slice. A new crate, `agl-check`, takes a package in memory and reports:

| Code | Rule |
| --- | --- |
| E0150 | A file's `module` line must be the package name plus its directory under `src/` |
| E0152 | Variant names are unique within a module, across its files |
| E0153 | Two imports in one file with the same last segment |
| E0154 | The import graph of the package's modules is acyclic |
| E0160 | No binding reuses a visible name: local, parameter, module item or imported module (IMP-14, IMP-26) |
| E0161 | Unused local binding; includes a `guard`'s error name |
| E0162 | Unused import, with a safe fix |
| E0163 | `{name}` in a plain literal where `name` is a binding in scope |
| E0020, E0021, E0023, E0025, E0027, E0029, E0041 | An unknown name that is a foreign idiom (table below) |
| E0198 (provisional) | Import of a module that does not exist |
| E0199 (provisional) | Unknown lower-case name in an expression, or a qualifier that is not an import |
| E0999 (provisional) (now E0940, ruling #439) | `agl.toml` unreadable, or `[package] name` missing or not a module name |

| Unknown name | Code |
| --- | --- |
| `throw` | E0020 |
| `null`, `nil`, `undefined` | E0021 |
| `range` | E0023 |
| `this` | E0025 |
| `await`, `async` | E0027 |
| `print`, `println`, `console` | E0029 |
| `yield` | E0041 |

A name in this table that is bound (a local, an item, an import) is an ordinary name.

`agl check <dir>` runs the package check when `<dir>/agl.toml` exists; otherwise it keeps the
current per-file behaviour (syntax and E0010), so existing CLI tests and corpora are unchanged.
Only `src/**/*.agl` is loaded; `spec/*.spec.agl` waits for `agl test` (build step 3).

**Later slices** (each is a row in `docs/open-items.md`):

- **007 Items and visibility.** Upper-case names (types, variants, interfaces) resolve; members
  of an imported module (`quotes.quote`) exist and are `pub`; a variant from another module is
  named through it; duplicate items; redefining a prelude name; std module contents; the
  `deprecated use` path, E0170 and E0171 (CHK-2).
- **008 Types without generics** (DOC-SPEC 4 to 7). E0200, E0201 (CHK-1), E0210, E0109 with the
  `guard let` fix and E0111's inner pattern (CHK-2), constructor arity (P-9), E0310, E0311,
  E0320, E0330, E0331, E0400, E0910 (CHK-1), the method-based idioms E0028 and E0040 (L-19), and
  the safe E0161 fix on a whole `let`/`var` binding (N-15).
- **009 Generics and interfaces.** E0220, E0230, E0231, E0240, E0250, E0350, E0351.
- **Flow checks** (build step 4): E0107, E0108, E0110, E0112 (CHK-2), E0410–E0441, E0500s.
- **`agl api`** (build step 8): the `deprecated` line in `api.agli` (CHK-2).

## Design

**Crate.** `crates/agl-check` depends on `agl-syntax` and on `toml` (with `serde`) for the
manifest. It does no I/O. The `agl` binary reads the files.

```rust
#[derive(Clone)]
pub struct PackageSource { pub manifest: Vec<u8>, pub files: Vec<(String, Vec<u8>)> } // ("src/a/b.agl", bytes)
pub struct FileReport { pub file: SourceFile, pub diagnostics: Vec<Diagnostic> }   // sorted
pub fn check_package(src: PackageSource) -> Vec<FileReport>  // agl.toml first, then files by path
```

`Diagnostic` and `Span` stay single-file; each report owns its file's diagnostics, and
`SourceFile::name()` is the package-relative path, which `diagnostics.json` prints. `related` is
used only within one file. E0154 names the other modules of the cycle in its message (N-12).

**Stages** in `check_package`:

1. **Load.** `load_source` each file; then `fmt::check_file` (syntax diagnostics, or E0010).
2. **Gate.** If the manifest is bad (E0999) or any file has a lexer or parser diagnostic, stop:
   the names pass does not run (N-1). E0010 does not stop it.
3. **Modules** (`modules.rs`). Group files by directory. Expected path = package name, then each
   directory segment. E0150 on the `ModPath` with a safe fix to the expected path; no fix when a
   segment is not a module name (`[a-z_][a-z0-9_]*`, not `_`, not a reserved word). Files are
   filed under their directory's module either way. The package name obeys the same rule (E0999).
4. **Items** (`items.rs`). Per module, from every file: lower-case items (top-level `fn`, `let`
   constants, `foreign fn`) and upper-case constructors with their field counts (variants, record
   and newtype names). E0152 at each repeat of a variant name, in path-then-offset order.
5. **Imports** (`imports.rs`). Per file. Resolve each path: `std.<m>` against the DOC-SPEC 13 list
   (`string list math bytes time json task fs net http proc service sql c`; `std.test` could not be
   written, EX-3; DOC-SPEC rev 238 renamed it `std.testing`, which slice 007 checks); a path starting with the package name against the module table; a path
   starting with a `[dependencies]` key is accepted unchecked; anything else is E0198. E0153 at
   the later of two imports with one last segment, with a safe fix that deletes it when the paths
   are equal. The earlier one binds. An import whose name is a lower-case item of the module is
   E0160 at the import (N-14) and binds nothing.
6. **Scopes** (`scope.rs`). One walk per file, below.
7. **After the walk.** E0162 for each import that bound a name and was never used; its safe fix
   deletes the line, and the blank line after it when the import was alone in its group. Then
   cycles: Tarjan over the edges of used, resolved, package-internal imports (N-16); one E0154
   per strongly connected component with an edge (a self-import is one), at the edge with the
   smallest (path, offset).

**The scope walk.** It follows `Tree::preorder` with an explicit stack of open nodes, so no
recursion. State: a stack of scopes (owner node, bindings), a `visible: HashMap<name, Vec<id>>`,
and a binding arena (`name`, span, kind, `used`, `errored`).

| Node | Scope effect |
| --- | --- |
| `FnDecl`, `LawDecl`, `Lambda`, `ForallStmt` | Push on enter. `Param`, bare `LamParam` and `Binder` names activate at once as **parameters**; the names of a tuple `LamParam` pattern activate at once as pattern bindings |
| `Block` | Push on enter, pop on leave. A `ForStmt`/`WhileLetStmt` body first activates the loop pattern's names; a `guard`'s else block activates the error name |
| `MatchArm` | Push on enter; its pattern's names activate at once |
| `LetStmt`, `VarStmt` | Names activate on leave, into the enclosing scope |
| `GuardStmt` | Pattern names activate on leave, into the enclosing scope; not visible in the else block |

`FnSig` and `ForeignDecl` parameters have no body and bind nothing (N-10). A binding is a
`BindPat` name, a `VarStmt` name, an `IsPat` name, or a parameter.

Amended by 615: a binding shadows; activation clashes only within one binding form.

**Activation** checks `visible`, then the module's lower-case items, then the file's imports.
A hit is E0160 at the new name, with `related` on the earlier binding when it is in the same
file; the new binding is marked `errored` and not added, so later uses resolve to the earlier
one and neither gets E0161 (one root cause). A clash with an import marks the import used.
Two names in one pattern, or two parameters of one function, clash the same way.

**Uses.** Inside an `ensures` clause, `result` and `old` are the clause's words and resolve
first. A `NameExpr` with a `lower` token resolves innermost-out: binding (mark used), module
item, import (mark used). Otherwise it is the idiom code when the name is in the table above,
else E0199; either is reported once per name per file, at its first use (N-17). A qualifier
(`lower` then `.`) in a `PathType` or a `CtorPat` must be an import (mark used), else E0199. A
qualifier in a `deprecated use` path marks its import used and is otherwise left to slice 007.
An assignment's place is a `NameExpr`, so an assigned `var` counts as used (N-6).

**Pop.** Each binding of the scope that is not a parameter, not `errored` and not used gets
E0161:

| Binding | Fix |
| --- | --- |
| A name inside a tuple, constructor, loop, match-arm, guard or tuple-lambda pattern | safe: `x` → `_` |
| Sole positional sub-pattern `V(x)` where `V` declares one field | safe: `x` → `_` |
| Field shorthand `x` in `V(…)` where `V` declares two or more | safe: `x` → `x: _` |
| `V(x)` where `V`'s field count is unknown (not in this package or the prelude) | none (N-18) |
| `let x = e`, `let x: T = e` | review: `x` → `_` (N-15) |
| `var x = e` | review: `var x` → `let _` (N-15) |
| `else problem` | safe: `problem` → `_` |
| `x is T` | none (N-8) |

**E0163.** For each plain `StringLit` whose parent is not a test, bench, foreign declaration,
refinement or literal pattern (N-19): scan its `string_part` text, skipping escapes, for
`{ident}` or `${ident}`. If `ident` resolves to a binding, parameter or module `let` constant,
report one E0163 per literal at the first such placeholder, and mark the bindings used. Two
review fixes: add `f`, dropping the `$` of each `${` and escaping every other `{` and `}` as
`\{` and `\}`; or escape each matched `{` as `\{`.

## Errors and recovery

The pass runs only on a package that parses (N-1), so it never sees `Error` nodes. Lookups on the
tree use `get` and `Option`; a node of an unexpected shape is skipped. Cascades it must not
emit, each pinned by a rejecting case:

- E0160: no E0161 on either binding; no E0162 on a clashing import.
- E0153: no E0162 on the import that does not bind.
- E0198: no E0162 and no E0199 for its uses (the name still binds).
- E0163: no E0161 on the bindings it names.
- An unused import is not an edge, so a cycle through it is only E0162.
- E0199: one per name per file.
- A syntax error anywhere: no name diagnostics at all.

## Spec gaps

| ID | Question | Choice |
| --- | --- | --- |
| N-1 | Checking a package with syntax errors | Skip the names pass for the whole package, as F-16 skips formatting: a broken file's items are missing, so its siblings would get E0199 cascades |
| N-2 | No code for an unknown module or an unknown name | Provisional E0198 and E0199, from the top of the range (L-2). Ruled by the user (2026-12-01): E0199 for an unknown name |
| N-3 | Manifest errors | Provisional E0999 on `agl.toml`. Only `[package] name` and the `[dependencies]` keys are read |
| N-4 | Are imports per file or per module? | Per file: each file lists what it uses, so E0153 and E0162 are judged per file, and a file cannot use a sibling's import |
| N-5 | Which parameters E0161 covers | None: function, lambda, law and `forall` parameter names are part of a signature, and `_` is not a legal parameter name. The names inside a tuple lambda pattern are pattern bindings and are covered |
| N-6 | A `var` that is only assigned | Counts as used |
| N-7 | A `_`-prefixed name | No exemption: INV-11 allows no way to silence a diagnostic, and `_` is the discard |
| N-8 | Unused `x is T` | E0161 with no fix. **Spec gap:** no pattern tests a type without binding. Ruled as proposed (2026-12-01) |
| N-9 | What E0163's `name` is | Exactly `{ident}` or `${ident}` with no spaces, where `ident` is a binding: a local, a parameter or a module `let` constant. Functions are not bindings. One diagnostic per literal |
| N-10 | Which parameters E0160 covers | Parameters of forms with a body. `FnSig` and `foreign fn` parameters bind nothing |
| N-11 | `std` and dependency imports | `std.<m>` is checked against DOC-SPEC 13's module list; a dependency's modules are not checked until packages load dependencies |
| N-12 | Cross-file related spans | `Diagnostic` stays single-file; E0154 names the cycle in its message |
| N-13 | E0154 placement | One per cycle, at the edge with the smallest (path, offset) |
| N-14 | An import whose last segment is a lower-case item of the module | E0160 at the import: the import would bind a name the module already has. No E0162 for it. Ruled as proposed (2026-12-01) |
| N-15 | **Spec defect.** DOC-SPEC 7 says E0161 "carries a safe fix", but `let x = load(io)` → `let _ = load(io)` discards a `Result`, which E0331 rejects | Until types exist, the fix on a whole `let`/`var` binding is `review`. Slice 008 makes it safe when the type is not a `Result`, resource or task. Ruled as proposed (2026-12-01) |
| N-16 | Cycle edges | Only used, resolved imports inside the package. An unused import gets E0162 and no E0154 |
| N-17 | E0199 granularity | Once per name per file, at the first use: the root cause is one missing import or binding |
| N-18 | `V(x)` with an unknown field count | No fix: `_` and `x: _` are each wrong for one of the two readings. Slice 007 resolves `V` |
| N-19 | Where E0163 applies | Literals in expressions. Test and bench names, foreign symbols, `matching` patterns and literal patterns must be plain (P-23), so the add-`f` fix would be wrong there |

## Conformance plan

Each case is a package: `agl.toml` (`name = "app"`), `src/…`, and `diagnostics.json` for a
rejecting case. Cases are `agl fmt`-clean. The harness also applies every safe fix, re-checks,
and requires that exactly that diagnostic disappears. A sweep test runs the check over each
`conformance/examples/` file as `src/main.agl` of a package named by its `module` line, and
expects nothing.

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0001-module-paths` | accepts | E0150: root and nested modules, two files in one module |
| `check/0002-imports-used` | accepts | E0162: uses in an expression, type, pattern, `deprecated use` path, `f` placeholder; `std` and dependency imports; E0153: one last segment in two files; E0154: a diamond |
| `check/0003-scopes` | accepts | E0160: sibling blocks, match arms, loops, guard and else name scoping |
| `check/0004-parameters-exempt` | accepts | N-5, N-10 |
| `check/0005-plain-literal-braces` | accepts | E0163: unbound name, function name, `\{x}`, `{3}`, `f` literal, test name |
| `check/0006-variants-per-module` | accepts | E0152 across modules |
| `check/0007-ensures-result` | accepts | `result` and `old` in `ensures` |
| `check/0008-every-binding-used` | accepts | E0161: every binding kind used, `else _`, an assigned-only `var` (N-6) |
| `check/0009-idiom-words-bound` | accepts | the idiom table: `range` bound locally, `print` as a field and method |
| `check/1001-module-path-mismatch` | rejects | E0150 with fix |
| `check/1002-module-dir-not-a-name` | rejects | E0150 without fix: `Util/` and reserved `test/` |
| `check/1003-duplicate-variant` | rejects | E0152 across files |
| `check/1004-import-clash` | rejects | E0153 without fix, no E0162 |
| `check/1005-duplicate-import` | rejects | E0153 with fix |
| `check/1006-import-cycle` | rejects | E0154, N-13 |
| `check/1007-import-self` | rejects | E0154 |
| `check/1008-unused-import` | rejects | E0162 with fix |
| `check/1009-cycle-through-unused-import` | rejects | N-16 |
| `check/1010-unknown-module` | rejects | E0198 for package, std (`std.nope`) and unknown roots; no cascade |
| `check/1011-import-in-sibling-file` | rejects | N-4: E0199 for a qualifier imported only by a sibling |
| `check/1012-shadow-local` | rejects | E0160, no E0161 |
| `check/1013-shadow-parameter` | rejects | E0160: parameter vs item, duplicate parameters, `forall` binder |
| `check/1014-shadow-module-item` | rejects | E0160 |
| `check/1015-shadow-imported-module` | rejects | IMP-26, no E0162 |
| `check/1016-shadow-pattern-and-closure` | rejects | IMP-14: arm binding, lambda parameter, `(a, a)`, guard error name |
| `check/1017-import-names-an-item` | rejects | N-14 |
| `check/1018-unused-let-and-var` | rejects | E0161 review fixes (N-15), `_x` (N-7) |
| `check/1019-unused-pattern-bindings` | rejects | E0161 safe fixes: tuple, positional, shorthand, loop, arm, tuple-lambda; none for unknown count (N-18) |
| `check/1020-unused-guard-error-name` | rejects | E0161 on `else problem` (CHK-2) |
| `check/1021-unused-is-binding` | rejects | N-8 |
| `check/1022-placeholder-in-plain-literal` | rejects | E0163 and its fixes, other braces escaped, no E0161 |
| `check/1023-dollar-placeholder` | rejects | E0163 on `${x}` (L-26) |
| `check/1024-unknown-name` | rejects | E0199 in an expression and as a qualifier, once per name (N-17) |
| `check/1025-foreign-idiom-names` | rejects | E0020, E0021, E0023, E0025, E0027, E0029, E0041 |
| `check/1026-bad-manifest` | rejects | E0999 |
| `check/1027-reserved-package-name` | rejects | E0999 on `name = "test"` |
| `check/1028-syntax-error-stops-names` | rejects | N-1 |

## Review

- spec-reviewer (design, 9bd4374): fix-then-ship — 9 MAJOR, 6 MINOR, all folded into this
  revision: whole-binding fix is review (N-15), reserved words in module names, tuple lambda
  patterns, idiom table widened, import vs item (N-14), `deprecated use` paths left to 007,
  pinning cases and gap rows added, `result` first in `ensures`, E0163 fix escapes other braces
  and excludes functions, E0199 once per name, `std.test` dropped (since rev 238 it is `std.testing`, design 007).
- spec-reviewer (review, fff1246): fix-then-ship — 5 MAJOR fixed in the fix pass: `\u{…}`
  escapes skipped by the E0163 scan (false E0163 and corrupting fixes), SQL arguments recorded
  under N-19 as slice 008's, idiom table and E0999 coverage widened (cases 009, 125, 129–131).
  MINORs fixed: package name `std`, `..` makes the shorthand fix certain, same-file E0152 and
  block-literal and constant E0163 cases, sub-pattern discard recorded under N-15.
- rust-reviewer (review, fff1246): fix-then-ship — 3 MAJOR fixed: the `\u{…}` scan, cycle
  detection now one iterative Tarjan pass (was O(n³); its tie-break also compared a span with
  itself), unit tests for odd manifests and sources. MINORs fixed: empty `src/` is a usage
  error, `serde_json` is a dev-dependency, dependencies named `std` or after the package are
  dropped, `qualifier` no longer allocates. Left: each clean file is parsed twice (`parse_file`,
  then `fmt::check_file`); the fix harness counts by (file, code), not span.
