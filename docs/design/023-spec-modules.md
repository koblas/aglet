# 023: Files under `spec/` are modules of their own

**Implements:** DOC-SPEC (rev 284) 3 (module path, imports, visibility), 12 ("Tests": the
specification and integration test rows, the paragraph on test files), 14 (E0800, E0801,
E0820, E0821 labels). The user's rulings on TS-2, TS-3, TS-4, TS-6, TS-9, TS-10 and TS-O2
(2026-12-03, rev 284). **Status:** built

## Scope

| In | Out |
| --- | --- |
| The checker loads `spec/**/*.agl` beside `src/**/*.agl`. Each file under `spec/` is a test file in a module of its own, `<package>.spec[.<dir>…]` | §3 import and package changes of revs 275–283 (one-token qualifiers, aliases, handles, `agl.lock`, E0155, E0157–E0159, E0920–E0922): their own slice |
| `t.system()` is legal in `spec/**/*.integration.agl` (E0821's accepting side), E0821 everywhere else | Running any test (`agl test`, `--integration`): TS-O1 |
| `agl check` and the check conformance harness read `spec/` | §12's "a `bench` lives in a file under `spec/`": benches are type-checked wherever they are; the placement rule (E0800) was built later (TS-O4, #60) |
| Labels and explanations of E0800, E0801, E0820, E0043 match the rev 284 code table and §12 | |

## Design

- *Paths* (`modules.rs`). `pub fn is_source_path(path)`: `src/**/*.agl` or `spec/**/*.agl`.
  `check_package` documents that contract; the CLI and the harness walk `src/` and `spec/` and
  keep what it accepts. A file kind per unit replaces `test_file: Vec<bool>`:
  `enum FileKind { Shipped, UnitTest, Spec, Integration }`, with `is_test()` true for the last
  three. `UnitTest` is TS-1's `src/…/<name>_test.agl`; every file under `spec/` is `Spec`, or
  `Integration` when its name ends `.integration.agl` with a non-empty stem.
- *Module path.* `dir_segments` keeps `spec` as the first segment, so `spec/a.spec.agl` is in
  `app.spec` and `spec/quotes/b.spec.agl` in `app.spec.quotes`, checked by E0150 as any file.
  Directory names under `spec/` must be module names, like those under `src/`.
- *`src/spec/` is reserved.* §3 makes `src/spec/` the module `app.spec`, and §12 gives that path
  to `spec/`. Every directory under `src/spec/` gets a module of its own, left out of `by_path`,
  and one E0150 at the module line of its first file, no fix: rename it. So the two never share a
  namespace, `import app.spec` always names the test module, and the report lands on the shipped
  file to change, not on a protected one (INV-12), whether or not `spec/` exists.
- *Visibility.* Nothing new. A spec module imports `app` or `app.quotes` and sees `pub` items
  through ordinary import rules: a private one is E0197, an unimported name E0199. The spec files of
  one module share its namespace (TS-3, unchanged `may_use`).
- *Importing a module of test files only* (`imports.rs`). From another module, it is E0801 at the
  import, whose target becomes `Unknown`: the name binds, its uses add nothing, it is no edge of
  the import graph and never E0162. So `src/main.agl` with `import app.spec`, tested by a spec file
  with `import app`, gets one E0801 and no E0154. `pub` on a spec item therefore changes nothing
  outside its module (TS-16).
- *Items of an integration test file* (`may_reach`). A file that is not an integration test file
  and uses one, as a name, a type, a bound or a method, gets E0821 at the use (TS-15): otherwise a
  spec test could call `real(t)`, a helper beside it that returns `t.system()`, and run against the
  real `Io` by default (INV-10). `Package::test_use` holds the E0801-or-E0821 choice for both the
  scope walk and the member pass. Each use is reported, as E0801 is.
- *Impls in an integration test file* (`test_impls.rs`). An `impl I for T` there is E0821 unless
  `T` is declared in an integration test file (TS-17): a plain test could otherwise call it as
  `x.world(t)`, which names neither `I` nor the impl, or pass `T` to a `T: I` bound, with no use
  to report. An integration `I` is not enough: `impl World for Int` would reach every `Int`.
- *E0821* (`member.rs`): only when the calling unit is not `Integration`.
- *E0800, E0820, E0170 exemption*: driven by `is_test()`, so they cover `spec/` unchanged.
- *Messages that say `src/`.* E0150 names the root the file is under. E0198 takes the root from the
  import's path: `app.spec.x` is looked for in `src/spec/x/` or `spec/x/`, anything else under
  `src/`.
- *Explanations.* E0043, E0150, E0800, E0801, E0820 and E0821 mention `spec/`; the labels follow
  the rev 284 code table.

## Errors and recovery

| Code | Where | After it |
| --- | --- | --- |
| E0150 | Spec file's `module` line disagrees with `app.spec…` (safe fix), bad directory name under `spec/`, or a directory under `src/spec/` (no fix, once per directory) | Unit stays in its module; no cascade |
| E0197 | Private item of `app` used from `spec/` | As any private use |
| E0801 | Another module imports a module of test files only | Import binds, target `Unknown`: no use, E0162 or E0154 follows |
| E0821 | `t.system()` in a `*.spec.agl`, another `spec/` file or a `src/` test file; an integration file's item used from any other file | Result `Io`; the item resolves |

## Spec gaps

- **TS-12** Which files under `spec/` load. §12 names `*.spec.agl` and `*.integration.agl`; §3 says
  "a file under `spec/` is a module of its own" and benches live under `spec/`. Reading: every
  `spec/**/*.agl` loads and is a test file; only `*.integration.agl` may call `t.system()`. A
  helper file there is shared by the module's spec files (`check/0038`). An empty stem
  (`spec/.integration.agl`) is a plain spec file, as TS-1 has it for `_test.agl`. Whether the runner
  runs a test function written in a plain `spec/` file, not a `*.spec.agl`, is the runner's (TS-O1).
- **TS-13** Nested directories under `spec/`: `spec/quotes/` is `app.spec.quotes`, "named by its
  directory like any other" (`check/0038`).
- **TS-14** Spec defect (W-2): §3 makes `src/spec/` the module `app.spec`, and §12 gives that path
  to `spec/`. Reading: `src/spec/` is reserved, one E0150 for the whole tree at its first file
  with a `module` line (`check/1111`). Ruled by the user at rev 286 (#58).
- **TS-15** §12 lets the test files of one module see each other's items, and §8 gives the real
  `Io` to integration tests only (INV-10). Both cannot hold for a helper in an integration file.
  Reading: INV-10 wins, so a use of an integration file's item from another file is E0821
  (`check/1105`, `check/0038`). Ruled by the user at rev 286, with TS-17 (#59).
- **TS-16** An import of a module of test files only, from another module, is E0801 at the import,
  in place of an E0801 at each use and the E0154 or E0162 the import would add (`check/1110`). It
  also covers a `src/` module of `_test.agl` files only. An `impl app.I for app.T` in a spec file is
  E0231, which wins over E0801.
- **TS-17** An interface `impl` in an integration test file: E0821 unless its type is declared in
  one (`check/1105`, `check/0038`). Unlike TS-10, an integration interface does not suffice, since a
  method call never names the interface. Extends TS-15; ruled by the user at rev 286 (#59).

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0038-spec-modules` | accepts | `module app.spec` and `app.spec.quotes`; `import app` / `import app.quotes` and `pub` items; two spec files and a helper file sharing items; a test parameter not named `t`; `Test` and `std.testing` in `spec/`; a deprecated function used from `spec/`; `t.system()` in an integration file and in a helper shared by two of them |
| `check/1109-spec-module-line` | rejects | E0150 for `module app` and `module app.quotes` in `spec/`, with the safe fix; a bad directory name under `spec/` |
| `check/1110-spec-visibility` | rejects | E0197 for a private `app` function and constructor; E0199 for an unqualified name of `app`; E0801 at the import of `app.spec` from shipped code, a `src/` test file, another spec module, and the module under test (no E0154) |
| `check/1111-src-spec-reserved` | rejects | E0150 once for `src/spec/` |
| `check/1105-system-io` | rejects | E0821 in a `src/` test file, a `*.spec.agl` and a plain `spec/` helper, and at a spec file's use of an integration file's helper |

## Review

- spec-reviewer (design, ebefbe4): fix-then-ship. BLOCKER fixed: E0821 for an integration file's
  item used elsewhere (TS-15, to the user). 4 MAJOR fixed: `src/spec/` reserved and reported at
  its own file (TS-14, to the user); `pub fixture` so 1110 reaches E0801; E0801 at the import of a
  test-only module with no E0154 (TS-16); the bench placement rule scheduled (TS-O4). MINORs
  fixed: E0198 root from the import path, TS-12's empty stem and runner question, the extra cases,
  the explanations, the decision records.
- spec-reviewer (review, 2d2c85d): fix-then-ship. BLOCKER fixed: an interface `impl` in an
  integration file reached the real `Io` with no report (TS-17). MAJOR fixed: TS-15 pinned for a
  type, a variant and a method. MINORs fixed: one E0150 for all of `src/spec/`; TS-16 pinned for a
  `src/` test-only module; E0231 over E0801 recorded and pinned; the E0198 `spec/` message pinned.
  Left: E0198 for `import app.spec` when only `src/spec/` exists says "no `.agl` file in `spec/`",
  which is true; the E0150 at `src/spec/` names the cause.
- rust-reviewer (review, 2d2c85d): fix-then-ship. 3 MAJOR fixed: cases for an integration file's
  type and method, for E0198's `spec/` message, and for a spec module importing itself (E0154).
  MINORs fixed: `src/spec/` reported at the first file with a `module` line; E0198 names only
  `spec/…`; `imports.rs` branches once; the harness filters with `is_source_path`; one
  `Package::test_use`. Kept by design: one E0821 per use (TS-15).
- spec-reviewer (review round 2, 8a04e4f): fix-then-ship. BLOCKER fixed: TS-17 accepted an impl
  whose interface alone was integration-declared, so `1.world(t)` reached the real `Io` from a
  plain test; now only the type counts.
