# 026: agl api and api.agli

**Implements:** DOC-SPEC 3 (`agl api`, `api.agli`), 5 (Deprecation: "`api.agli` shows the clause"),
8 (`reaches`, `foreign` line), 9 (trap kinds), 13 (api.agli notation), 14 (`agl api [--check]
[--diff <rev>]`, "Interface files"), 15 build step 8 (the `agl api` part). **Pitfalls:** IMP-10.
**Invariants:** INV-11 (bypasses visible through the traps line), INV-12 (`api.agli` protected).
**Picks up:** #55; #41 (CHK-2: the `deprecated` line in `api.agli` only). **Status:** built (spec rev 297); reach refined by design 069

## Scope

`agl api` writes `api.agli` for every module under `src/`; `--check` fails when one is stale;
`--diff <rev>` labels the change since a git revision. Not in scope: `agl query` and the test
cache (rest of step 8, later slices); `agl oracle-diff`; precise traps through dependency packages
(over-approximated here; #84); `spec/` test modules, which DOC-SPEC 12 makes modules
but whose items are never public API and whose files are already protected (API-3); `foreign` on
a function that may abandon a foreign resource (#85; built by design 069).

## Design

**Library (agl-check, no I/O).** New module `api.rs`:

```rust
pub struct ApiFile { pub path: String, pub text: String }        // src/quotes/api.agli
pub fn api_package(src: PackageSource) -> (Report, Option<Vec<ApiFile>>) // None unless clean
pub fn check(expected: &[ApiFile], existing: &[ApiFile]) -> Vec<FileReport> // E0930
pub struct Entry { pub module: String, pub key: String, pub text: String }
pub fn entries(text: &str) -> Vec<Entry>                          // split an api.agli
pub enum Label { Patch, Minor, Major }
pub fn classify(old: &[ApiFile], new: &[ApiFile]) -> (Label, Vec<Change>)
```

`api_package` runs the whole check; any error diagnostic (E0010 included) means no files: an
interface of code that does not check is not an oracle. Otherwise one file per `src/` module, in
module order. Test files (`*_test.agl`) and `spec/` modules contribute nothing.

**Rendering.** Each `pub` item becomes one entry; entries are separated by one blank line, sorted
by key in byte order (so types, upper case, come before functions and constants). Layout comes
from the formatter, never from the source: the item's significant tokens before its own body
(comments dropped; a block inside a clause kept) are joined into a synthetic declaration with an
empty body `{}`, formatted with `fmt::format`, and the `{}` removed. The body never reaches the
formatter, so editing a body cannot change `api.agli`. What is formatted is the printed form: a
method is formatted without `pub`, an associated function under a name padded to the width of
`Owner.name`, an `impl I for T` method inside its `impl` block (a wrapped header
is taken from the formatted output). Each declaration keeps its `///` lines, members included
(ruling #82); `--diff` ignores them, so a doc edit is a patch. Qualifiers are canonical, not as
written: a module's package-wide alias if it has one (E0159 makes it unique), else its last
segment, so moving a function between files changes nothing. Each `UnionType`'s members are
sorted by qualified name (IMP-10): `my_service.inventory.Error` before `my_service.quotes.Error`;
a prelude type by its bare name.

| Item | Entry (key) |
| --- | --- |
| `pub fn` | Its header with every clause (`requires`, `ensures`, `deprecated use`, `noalloc`) in formatter order, then derived lines (`f`) |
| `pub type` | Whole declaration. `pub opaque type` prints its header only: `pub opaque type Quote<T>` (`Quote`) |
| `pub interface` | Whole, `law` bodies removed (`I`) |
| `pub let` | `pub let max: Int`, no initializer (`max`) |
| inherent `pub fn` / `pub let` of a `pub` type | DOC-SPEC 13 notation: a method `fn percent(self, …) -> Money`, an associated function `Money.usd(cents: Int) -> Money`, a constant `Money.zero: Money`; each function with its clauses and derived lines, placed after the type's entry, sorted by name (`Money.percent`). An inherent impl with type parameters adds its header line (`impl<T: Show> Box<T>`) before its members. Sorting is by (type, rank, name), not by key text |
| `impl I for T`, both visible outside the module | A block after `T`'s methods: the header, then every method as `fn cmp(self, other: Money) -> Ordering` with its clauses and derived lines, so a trap in an impl that `sort()` or `<` reaches is visible (key: the header line, `impl Show for Holder<Int>`). A blanket impl (`impl<T: Show> Describe for T`) sorts with its interface |
| `pub foreign fn`, `pub foreign resource type` | As written (symbol kept); a foreign fn also gets the `foreign` line |

The file starts `module <path>`, a blank line, then the entries. Derived lines, indented two
spaces after the clauses, in DOC-SPEC 3's order:

- **`reaches A, B`**: the DOC-SPEC 8 capability types (`Io Clock Net Fs Rand Env Proc Console Log
  Group`; not `Task`, not `Test`) among the parameters, receiver included (the impl's type: `impl Fetch for
  Net`), deduplicated, sorted.
- **`traps K, …`**: `Assertion`, `Contract`, `Todo`, sorted, from the fixpoint below.
- **`foreign`**: present when the function is foreign or reaches one.

**Call graph (type pass).** `infer::Walk` records every *reference* from a body to a package
function: at each `Env::item_sig` site (names, imported names, methods, interface methods on a
known type, resolved interface paths), plus a function passed as a value. Calls it cannot resolve
to one item take every package impl method that could run: a call through a bound `T: I` or an
unresolved `I.m(...)` adds every package `impl I for _`'s `m`. Implicit dispatch also reaches
package impls: a body that uses `<`, `<=`, `>`, `>=`, `+`, `-`, `*` on non-numeric operands, an `f`
literal placeholder, or calls into the prelude or std (which may call `cmp`, `show`, … through a
bound) adds the package impls of `Ord`, `Show`, `Add`, `Sub`, `Mul`. Lambdas count for the
function that lexically holds them. Own facts are read from the body's syntax: `assert` gives
`Assertion`, `todo` gives `Todo`, any `requires`/`ensures` gives `Contract` (no contract is proved
statically before build step 6; when step 6 proves some, those lines disappear and `--diff` labels
it major). Clause expressions are part of the function, so `requires valid(x)` reaches `valid`.
A constant is a node too: a function naming constant `ops` reaches what its initializer reaches
(`let ops = [boom]`). The std adds a trap only where DOC-SPEC 13 gives a contract: `Rand.int`
(`requires low <= high`) adds `Contract`. A dependency is not checked here (N-11), so any use of a
dependency module's member adds `Assertion`, `Contract` and `Todo`; so does, in a package with
dependencies, dispatch on a value that may be of a dependency's type (a type parameter, a value
the pass leaves untyped: an operator, an interpolation, a method or a std call on it, or a call
through a bound). Each adds `foreign` when `[grants] foreign` names any package but the root,
since a dependency may reach a granted package through manifests this one cannot see. Function
values: naming a function other than as a callee reaches it and marks it taken; a call through a
function value reaches every taken function (associated functions included) and every function
holding a lambda, and a dependency member taken as a value adds the dependency facts (one hub node,
as for implicit dispatch, so the graph stays linear). The facts flow to `Typed`, and `api/graph.rs`
solves the fixpoint with a worklist (recursion is legal). Over-approximation is the goal: a
missing trap hides an INV-11 bypass; an extra one costs a reader a look.

**CLI.** `agl api` writes changed files and removes an `api.agli` in a `src/` directory that is no
longer a module, printing each path. `--check` writes nothing and reports E0930 per failing file
(stale, missing, not in a module), exit 1 if any. `--diff <rev>` reads the committed files at `<rev>` with
`git show <rev>:<path>` (`git ls-tree` to list them), compares them with freshly generated ones,
and prints the label and the changes; exit 0. A `<rev>` with no interface file is a usage error
(exit 2): labelling everything "added" would call a removal minor. `--check` and `--diff` are
exclusive. On a package with errors each prints the diagnostics only. `--json` prints one object
per line; E0930 has the DOC-SPEC 14 diagnostic shape. A run whose check reports any diagnostic
returns no file list at all, so it can never read as "no modules" and remove committed files.

**Diff classifier.** Entries are matched by (module, key). Removed or text-changed → major, except
when the only change is an added `deprecated use` line → minor. Added → minor. Otherwise patch.
The label is the largest change. A module missing at `<rev>` has all entries added.

## Errors and recovery

E0930 (ruling #83, rev 297): stale (span: first differing line), missing (empty span), not in a
module (first line). Stale and missing carry a safe fix whose edit writes exactly what `agl api`
would; the suite checks that. A package with errors: its diagnostics are printed as `agl check`
prints them, exit 1, nothing written or removed. `git` failing or an unknown `<rev>`: usage error, exit 2.

## Spec gaps (decisions API-1 to API-9; one ruling issue for the format, one for `--check`)

1. **API-1 Layout source.** Formatter on a synthetic header, so bodies never move the layout.
2. **API-2 Sort key and placement.** Byte order of key; methods after their type (DOC-SPEC 13).
3. **API-3 What is listed.** Opaque header only; constants without initializer; `impl I for T` as a
   block; `///` kept (ruling #82); no test files; foreign items as written plus `foreign`.
4. **API-4 Union order.** Sorted by text (IMP-10).
5. **API-5 `reaches`.** DOC-SPEC 8 table only, sorted.
6. **API-6 `traps`.** Over-approximation rules above; every contract counts until step 6; std adds none; dependencies unseen (#62).
7. **API-7 Blocking.** Any error, E0010 included, blocks generation.
8. **API-8 `--check`.** E0930 for missing, stale and orphan files (ruling #83).
9. **API-9 `--diff`.** Entry-keyed classifier; only-added-`deprecated` is minor.
10. **C-5 Conformance kind.** DOC-SPEC 15 has no `api/` kind; add `conformance/api/XNNN-name/`:
    a package whose committed `src/**/api.agli` files are the expected output. `0NNN`: `--check`
    passes. `1NNN`: `--check` fails or the check reports errors; `expected.json` holds the
    diagnostics, E0930 included. A case with `before/**/api.agli` also has `diff.json`, the classifier's
    output against those files. Blessing rewrites `api.agli` (accepting) and the JSON files.

## Conformance plan

| Case | Pins |
| --- | --- |
| api/0001-items | every item kind; a private type's members and impls in a sibling file not listed; `///` kept on items, members, impl fns, interface members, a plain comment dropped; private items absent; opaque header; constant; methods, associated fns, `impl I for T`; sort |
| api/0002-deprecated | `deprecated use` on a function and a method (CHK-2) |
| api/0003-reaches | one, several (sorted, deduped), none; `Task`/`Test` not listed; receiver of `impl Fetch for Net` |
| api/0004-traps | own `assert`/`todo`/`requires`/`ensures`; transitive, recursive, through a lambda, a function value, a bound call, an operator on a package `Ord`; a pure function without `traps`; a call through a function parameter and a record field (`apply`, `exec`) |
| api/0005-union-sort | unsorted union printed sorted; comment inside a signature dropped; `bill.Error` printed by the package-wide alias where a file wrote `billing.Error` |
| api/0006-layout | a long header breaks as `agl fmt` does; body length does not change it; a block inside `requires`; a wrapped `impl` header |
| api/0007-modules | several modules, an empty module (just `module`) |
| api/0008-foreign | `pub foreign fn` with `foreign`, a caller reaching it; dependency members; dependency-typed values under `<`, `f"{}"`, a method, `sort()`; a bound call |
| api/0009-dispatch | derived lines on a method, an associated fn and an `impl Ord for T` method; traps through `f"{x}"` (`Show`), a union method, `Rand.int`, a clause expression, a constant holding a function, and across modules |
| api/1001-stale | E0930: edited signature, missing file, orphan file; fixes yield the generated text |
| api/1004-derived-stale | E0930 when only a `foreign`, a `reaches` or a `deprecated use` line is missing |
| api/1003-callee-trap-stale | a callee gained an `assert`: the caller's committed entry lacks `traps` (INV-11) |
| api/1002-check-errors | a package with an error: diagnostics, no files |
| api/0010–0014 diff | major (removed, changed), major (derived line only), minor (added), minor (deprecated only), patch |
| CLI test | `agl api` writes, `--check` (text and `--json`) exit codes, `--diff HEAD`, unknown `<rev>`, a package with errors keeps its committed file |

`agl api` reads only `src/`; the existing `check/` suite is untouched.

## Review

- spec-reviewer (design, r1): fix-then-ship. BLOCKER (dependency calls unseen) fixed by the
  dependency over-approximation; MAJORs fixed in the note: std contracts (`Rand.int`), constants
  and clauses in the graph, `impl I for T` blocks with derived lines, canonical qualifiers and
  qualified-name union order, keys and sort by rank, added cases. MINORs: printed-form formatting,
  `--diff` with no files at `<rev>`, recovery, step-6 note and `Test` taken; foreign-resource
  abandon and `spec/` modules recorded as scope. Union calls and clause expressions were already
  in the recorder (`union_call` records the dispatch). `--diff` stays in this slice: it is the
  classifier plus one git call.
- rust-reviewer (review, e9407ea): fix-then-ship. 3 MAJOR fixed: a block inside a clause was
  dropped, a wrapped `impl` header was mangled, implicit dispatch edges grew as fns × impls (now one
  hub node). MINORs fixed: a run with only warnings returned no files and could remove every
  committed one (`api_package` now returns `Option`), `ls-tree` without `-z`, unknown `<rev>`
  message, `_` in union sort keys. Deferred: #87 (renderer fallbacks), #88 (reach recording on
  every check), #89 (`--diff` duplicate keys, untested CLI branches).
- spec-reviewer (review, e9407ea): fix-then-ship. BLOCKER fixed: dependency-typed values and
  bound calls now add the dependency traps. MAJORs fixed: `foreign` for any dependency use when a
  non-root package is granted; a private sibling type's members hidden; receiver `reaches`; calls
  through function values reach every taken function (API-6); alias-qualified case. MINORs fixed:
  CLI tests for a `<rev>` with no files and `--check --diff`; `api/1004-derived-stale`. Its note on
  E0930 predates ruling #83.
- spec-reviewer (review r2, e235b68): fix-then-ship. (a) (b) (d) (e) sound; 2 MAJOR fixed: an
  associated function or a dependency member taken as a value now reaches the function-value hub;
  MINOR fixed: `api/0004` pins `Type.assoc` and a list element, `api/0008` a dependency member.
