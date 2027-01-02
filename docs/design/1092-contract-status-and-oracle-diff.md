# 1092: How a contract is backed, and loosened safeguards

**Implements:** DOC-SPEC 12, "How a contract is backed"; DOC-SPEC 3, "Loosened safeguards"; DOC-SPEC 14, `query contracts` and `oracle-diff`. **Revises:** NT-3, RQ-7, API-6, API-12, IN-6 (each says every `ensures` is checked or counts). **Pitfalls:** IMP-13. **Status:** built

## Scope
An `ensures` clause proved by the interval rules, `agl query contracts [fn]`, and `agl oracle-diff <rev>`.
Not here: the four access rows of the safeguards table (access, capability type, narrowing, trust in C),
which wait for the capability types. They are one more entry in `oracle::ROWS`.

## Design

**1. Proving `ensures`** (`infer/interval.rs`, new `interval/ensures.rs`). `Prover::ensures(f)` runs for each
function with a body and an `ensures` clause. `Walk::summary` learns to read `ensures` clauses through the same
`Reader`, with one more parameter, `result`, used for the nodes in `Facts::clause_results`; any `old(…)` is
`Clause::Unknown`. The *exits* of `f` are the `leaves` of its body and of each `return e` that is not inside a
lambda. At each exit `result` has the leaf's interval met with the declared result range, and every parameter has
its **declared range**, which holds on entry and after any change. A clause is proved when there is at least one
exit and `decide` is `Some(true)` at every one. (A function with a unit result and no tail has one exit, its end,
where `result` has no interval.) A tainted or empty interval proves nothing, as for `requires` (RQ-5, IV-19b). So
does an exit whose type the prover has no interval for. `?` leaves only a function whose result is not an
integer, where `result` has no interval. Nothing is reported for a clause that is false: that is new
behaviour the spec does not name.
Result: `Facts::ensures_proved: HashSet<u32>`, clause nodes. Consumers:
- `lower/body.rs` `contract` leaves a proved clause out, so neither backend checks it. The contract test stays: the
  function can still trap.
- `api/graph.rs`: a proved clause no longer makes `traps Contract`. `notrap.rs`: nor is it a site.
- The incremental cache keeps the fact with the others.

**2. The summary** (new `agl-check/src/oracle/`). `Ask::safeguards` makes `names` build a `Summary` after the
type pass, from the root package's own units: functions (shipped files, with clauses and types), types, and tests.
It is plain data: no `Ty`, no node ids.
- `Func { key, name, canon, at, clauses, parts }`. `key` is the qualified name; `canon` is the canonical
  text of the whole item with its own name blanked, a method's owner type
  and each token that resolves to the item itself included, so a renamed recursive function or type keeps its text. `Clause { kind, text, canon, consts, at, status, calls }`; `consts` is the
  name and initializer text of each package constant the clause names, through other constants too, and a clause is equal to another only when `consts` is as well; `status` is `proved` here or
  not yet known; `calls` counts, for `requires`, the direct calls in shipped files that prove it and those that do not.
  The count comes from `Walk::req_sites`, kept whole in `Facts` under this `Ask`.
- `parts`: each parameter (by name), record field, variant field and the result, with its `Shape { name, head, bounds, args }`:
  the refinement's own qualified name if it has one, the root type's name (`tuple`, `union`, `fn` for those, with their members as `args`), every level's `ir::Refine` (patterns as source text) and the arguments' shapes.
  A bound that is no constant is kept as its text.
- `Type { key, canon, at, ensures, shape, parts }`.
- `Test { key, kind: test | helper | law | example, canon, at, checks }`. Tests and helpers are the functions of test and
  `spec/` files, examples those of the synthetic units. `checks` holds the canonical text of each call in
  `Facts::test_methods`, of each other call with an argument of type `Test` (a helper that checks), and each `assert`, in order. `t.forall`'s text is its name and type arguments only, since the checks in its body are listed
  themselves. A law has one check: its parameter types and its body.
- **Canonical text** (`oracle/canon.rs`): a walk over the node with an explicit stack that writes each node's kind and its tokens, without
  comments, line breaks or a trailing comma. A name that means a package item, a dependency's too, is kept apart as that item's
  qualified name, so an import that now means another item changes the text, and a qualifier that a move makes necessary does not.

**3. Status** (`agl/src/contracts.rs`). Lowering gives the `ContractTest` of each function (TG-1);
`agl_interp::few_sets(prog, test) -> Option<bool>` says whether its argument sets are few, `None` for a parameter no generator reaches.
Not proved and no test, or `None`: `unchecked`. Few, and no code it can reach builds a `Map` or a `Set`, a std call that returns one included: `every input`. Otherwise
`sampled`. "Can reach" walks calls, function values, closures, constants and every implementation of a dispatched method, and is an
over-approximation: a small argument type cannot hold a `Map`, so a walked one was built there.

**4. `agl query contracts [fn]`**: one line a clause, in file order.
```
src/main.agl:4:3 app.pages: ensures result >= 0: proved
src/main.agl:9:3 app.at: requires i < n: 2 calls proved, 1 checked
```
`--json`: one object a line: `col`, `function`, `clause`, `kind`, `line`, `path`, and `status` or `proved` with `checked`. `[fn]` is matched
as in QY-2. No clause: nothing printed, exit 0.

**5. `agl oracle-diff <rev>`** (`agl/src/oracle.rs`).
- *The old package* is read from git into a `PackageSource` (`ls-tree -rz`, `cat-file --batch`), no checkout. A path dependency inside the repository is
  read at `rev` too, one outside it from disk on both sides; one inside it that the revision lacks (a submodule) is exit 2, and a committed link is followed within the revision; a git dependency is not read, as in every command today. Both packages must check; the new one's diagnostics are printed as `agl api` prints them (exit 1). An old one that
  does not check, no `agl.toml` at `rev`, an unknown revision or no repository is exit 2.
- *Protected paths*: `git diff --name-status --no-renames -z --relative <rev> -- .` and the untracked files, ignored ones too, kept when a pattern matches.
  The patterns are `agl.toml`, `agl.lock`, `spec/**`, and `[protect] paths` of **both** manifests, so a change cannot unprotect a file in silence.
  A small matcher: `**` is any number of whole segments, `*` and `?` stay inside one, the rest is literal.
- *Loosened safeguards*: `oracle::diff(old, new) -> Vec<Change>` runs `ROWS: &[fn(&Pair, &mut Vec<Change>)]`, one function a row,
  one file a family (`clauses.rs`, `refine.rs`, `tests.rs`). `Pair` matches items first by `key`, then each old item left over with a new one that says
  the same (moved or renamed). Two items say the same when their texts are equal and each item they name is the same one or, where only
  one side has its name, says the same in turn: classes are split until no round splits one, so a mutual recursion is settled too. The
  matches give the new name of each old item, and every later comparison maps names through it, so a rename is not listed where the item is used. A test matches only a test of its own `kind`, so a test renamed to a helper is removed.
  Examples match by `canon` within their item first, then by order there, since their names are positions. Every match is one to one, here and for clauses and checks. `Change { row, item, path, line, col, old_side, before, after }`.

| Row | Listed |
| --- | --- |
| `ensures` | Each old clause with no equal `canon` in the new item. It is paired, in order, with a new clause the old lacks (`changed`), or `removed`. A new clause alone is not listed |
| `requires` | As above, and a new clause alone is `added`. Not for a new function |
| status | An `ensures` clause of the same `canon` whose status is weaker |
| refinement, type | `shape` of a matched type accepts more |
| refinement, part | A parameter, field or result whose new shape accepts more. Parameters match by name, then by position among the rest. Equal refinement names are skipped: the type's own row lists that |
| tests | A `Test` with no match; each old check with no equal in the matched one, `changed` or `removed` as for a clause |

  *Accepts more*: some bound of the old shape is not implied by the new one's. Integer and `len` bounds compare as ranges, float ones with
  their inclusiveness, patterns and uncomputed bounds by text. Different heads count as more when the old shape has a bound anywhere in it. Equal heads compare their arguments in turn.
- *Output*, sorted by path, line and row; an item that is gone has its old place, marked with the revision:
```
protected spec/quote.spec.agl: changed
src/main.agl:5:3 app.pages: ensures changed
  before: ensures result * size >= items
  after:  ensures result >= 0
main:src/main_test.agl:9:4 app.test_exact: test removed
3 to approve: 1 protected path, 2 loosened safeguards
```
  Exit 1 when anything is listed; else no output and exit 0. `--json`: one object a line, without the last line.

## Errors and recovery
No new diagnostic. Usage errors go to stderr with exit 2.

## Spec gaps
| Id | Question | Choice |
| --- | --- | --- |
| OD-1 | What a parameter is worth at an exit | Its declared range, not what guards prove there: sound when it was changed, and simple. `ensures result <= n` is out of reach of intervals anyway |
| OD-2 | A function that never returns (`todo`) | Nothing is proved: "proved" there would read as a promise |
| OD-3 | Status of a generic function | `unchecked`. It gets no contract test (TG-1). The spec's rule 3 says `sampled`; corrected there with this slice |
| OD-4 | Which calls `requires` counts | Direct calls in shipped files. A call through a function value is checked and not counted |
| OD-5 | Paths protected with no `[protect]` | `agl.toml`, `agl.lock`, `spec/**`, which the spec calls protected in its text |
| OD-6 | What a check in a test is | A call of a `Test` method, or `assert`. A value the arguments read, or a condition around the check, can change unseen |
| OD-7 | A revision the compiler no longer accepts | Exit 2: a partial answer would read as a clean one |
| OD-8 | A parameter that goes away | Not listed: no value is accepted that was refused |
| OD-9 | What `query contracts` lists | Functions and methods of shipped files. A record's `ensures` has no status in DOC-SPEC 12, and a test helper is no contract anyone calls |
| OD-10 | A clause that calls a function whose body is weakened | Not listed: the spec lists the clause. A changed constant is (`consts`) |
| OD-11 | A law | One test for each `impl` besides its declaration, since it runs once for each. Removing an `impl` lists them |
| OD-12 | Which clauses decide `every input` | The body, `requires` and the clause itself, so a new clause does not lower the status of another |
| OD-13 | An ignored file at a protected path | Listed as `added`, even one older than the revision: hiding it would take one line in `.gitignore` |
| OD-14 | A proved clause and the test generator | Its constants are no longer tried, as the clause is not in the lowered function |
| OD-15 | Two uses of a dependency's refinement | Compared by what they accept, since a dependency has no rows of its own |
| NT-3 | `@notrap` and `ensures` | Revised: a proved clause is no site. `requires` stays |

## Conformance plan
A new kind, `conformance/oracle/`: `before/` is committed in a temporary repository, `after/` replaces it, and `args`, `expected.txt`, `status` and `stderr.txt` are as in `query/`. An accepting case exits 0.

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| query/contracts-proved | accepts | tail, `if` and `match` leaves, `return`, a clause without `result` |
| query/contracts-statuses | accepts | every input, sampled, unchecked (effects, no `Data`, generic), sampled for a `Set` built inside; `requires` counts |
| query/contracts-not-proved | accepts | `old`, an exit that breaks it, a `mut` parameter, a clause that may overflow, `todo`, a `result` parameter of the program's own |
| query/contracts-json, contracts-one | accepts | `--json`; `[fn]` |
| query/contracts-unknown-fn | rejects | exit 2 |
| api/traps-proved-ensures | accepts | no `traps Contract` |
| check/notrap-proved-ensures, notrap-open-ensures | accepts, rejects | NT-3 |
| test/proved-ensures-still-runs | rejects | the function's own overflow fails its contract test |
| run/false-ensures-beside-proved | rejects | the clause left in still traps |
| oracle/clean-layout, clean-moved-and-renamed (recursive function, type with methods, test), clean-added (clause, test, an example above another, a new function with `requires`), clean-narrowed, clean-reordered-clauses | accepts | nothing listed |
| oracle/ensures (changed, removed), requires (added, removed, changed), clause-constant, record-ensures, status | rejects | the contract rows, before and after |
| oracle/refinement-type (integer, `len`, float, `matching`), refinement-part (parameter, field, result, a type argument, `Option<Pct>` to `Int`, `a.Pct` to a wider `b.Pct`) | rejects | the refinement row |
| oracle/test-removed (renamed to a helper, too), check-changed (`equal`, a helper call, one of two equal checks, `assert`, `t.forall`'s type), law (body, parameter type), example | rejects | the tests row |
| oracle/item-removed | rejects | its clauses and tests |
| oracle/protected (an untracked `spec/` file, too), protected-patterns, unprotected | rejects | the built-in paths, globs, a pattern dropped from the manifest |
| oracle/json | rejects | `--json` |
| oracle/unknown-revision, before-does-not-check, after-does-not-check, no-manifest-before | rejects | exit 2, 2, 1, 2 |
| `tests/cli.rs` | | a package below the repository root, no repository |

## Seen, not filed
- A test that returns before a check, and a check under a false condition, list nothing (OD-6).
- `git update-index --assume-unchanged` hides a protected file in the tree where it is set, not in a fresh checkout.
- A refined parameter of an interface's own method is not compared; those of its implementations are.
- Two types with equal definitions, both renamed and reordered, pair crosswise and list their uses.
- A `?` in a protected pattern does not match a new untracked file whose name has a character past ASCII there.
- A clause builds the map of every constant it reaches: 4,000 clauses over a chain of 4,000 constants take 18 s.

## Review
- spec-reviewer (design, a42d91a0): fix-then-ship; 11 MAJOR and 3 MINOR, all settled in this note.
- spec-reviewer (review, eae638ed): fix-then-ship; 5 MAJOR and 2 MINOR fixed in the next commit. No false `proved` in 5,287 clauses of 286 generated programs.
- rust-reviewer (review, eae638ed): fix-then-ship; 4 MAJOR and 2 MINOR fixed in the next commit.
- rust-reviewer (round two, c49244e8): ship.
- spec-reviewer (round two, c49244e8): fix-then-ship; 2 MAJOR on matching renamed items, fixed with `oracle/0010`, `0011`, `1033` and `1034`.
