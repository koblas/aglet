# 541: dependency reach by type, the escaped set (TL-11p)

**Implements:** DOC-SPEC 5 "Constants" (E0260, E0263; rev 533), ruled in #541 (notes U-41).
**Issues:** #541. **Invariants:** INV-1 (no ambient state), INV-11 (no missed static cycle).
**Status:** built

## Scope

Replace TL-11n's local-flow tracking of dependency values with a type-based, flow-insensitive rule,
as the user ruled on #541:

1. **Escaped set E.** The package functions that may have been handed to dependency code.
2. **E edges.** A dependency call, or a call with no signature, whose receiver or an argument has a
   type that holds `Unknown`, a function, or a type parameter not bounded by `Data`/`Json`, may call
   every function in E. No local is followed.
3. **E0263 through a package value call.** `foreign_reach` follows a plain `ValueCall` into the hub
   when the function it reaches there makes a dependency value call.

Every form in the issue body and comment is covered: tails, destructuring, binders, a module
constant, a `mut` parameter the callee fills. Dependencies stay unloaded (N-11); #62 step 2 loads
them.

## Design

Two hub nodes in the constant graph (`types/consts.rs`):

- **Taken hub** (today's hub): out-edges to every function taken as a value. Reached only by a
  package `ValueCall` (a call through a function-typed package value), as today.
- **Escaped hub** (new): out-edges to every function in E. Reached by a dependency call
  (path-named member, method on a dependency value, associated function) or a call with no
  signature whose receiver or some argument has a type that holds `Unknown`, a function, or a
  type parameter not bounded by `Data`/`Json` (`holds_fn_value`'s test, which walks package
  record fields and enum payloads; and `has_unknown`). A call with only `Data` arguments, or none
  (`billing.size(1)`, `billing.client()`), reaches nothing: by INV-1 it cannot carry a function
  (`check/0125`). This is the ruling's "restrict the hub's out-edges for dependency calls to E": a
  dependency call no longer reaches a function only ever taken into a function-typed package place
  (`check/0123`).

**E, collected in the inference walk** (`infer.rs`, beside `push_reach`): at each *escape site*,
add the content of the expression.

- **Escape sites:** an argument or receiver of a dependency callee, of a dependency constructor
  (upper-case last segment) or of a call with no signature; and any expression checked against an
  expected type that holds `Unknown`: a parameter of a package function, a payload of `Some` or of
  a variant, a record field, a `let`/`var` annotation, an assignment target, a return value or
  block tail against the return type. One predicate at the point where an expression meets its
  expected type, not a list of forms.
- **Content:** a package function name gives that function; a list, tuple, paren, `Some`,
  constructor or variant gives its parts' content; a lambda gives the functions its body takes as
  values (`fn() { step }` gives `step`); any other expression whose type holds a function or a
  type parameter not bounded by `Data`/`Json` gives **every** taken function (a wildcard: the
  value came through function-typed package flow, which is not followed); an expression whose
  type holds only `Unknown` gives nothing (its functions joined E where it was built: a type-level
  test is closed under value flow).

A dependency **constructor** call puts its arguments in E but gets no edge of its own: it builds a
value and calls nothing (TL-11m's `names_upper` precedent). This keeps
`check/0105-dependency-value-call-no-cycle` (`handler = billing.Handler(step)`, `step` reads
`handler.size`).

**Not in E: a lambda's own calls and reads.** `billing.Handler(fn(x: Int) -> Int { x + limit })`
stored in a constant and later given to `billing.apply` is a cycle no rule catches today. Putting a
lambda's reads into E flips `check/0105` (`limit = billing.apply(fn(x) { x + base })` puts `base` in
E, and `base = billing.apply(double)` then reaches itself), a pinned accept, so it goes to the user
as a `ruling` issue (#555) and is left out here.

**Gate (TL-11m, kept).** In a package with an error other than E0010, an escaped-hub edge is
dropped unless the call is a path-named dependency member and one of its arguments hands a
function by content (`passes_fn_value` = `Yes`): an `Unknown` from an error looks like a dependency
value, and one root cause gets one diagnostic (`check/1355`, `check/1392`); `billing.apply(step)`
still counts (`check/1359`, `check/1372`). Calls with no signature are gated as today.

**The #62 hook.** E membership and escaped-hub edges go through one predicate,
`opaque_dependency(&self, module) -> bool`, which returns `true` today; once dependencies load it
becomes `!loaded(module)`, one line.

**Deleted:** `local_hands`, `local_values`, `late_opens`/`late_open_calls`, `open_followed`, and
the `Hands::Followed`/`NotYet` arms that served them, if the cases allow.

**`foreign_reach` (consts.rs).** One back-walk from the foreign functions over (node, leg), leg
`Direct`, `Owed` or `Seen`: stepping onto the escaped hub gives `Seen`; onto the taken hub from
`Direct` gives `Owed`; other steps keep the leg. A constant counts only when reached on `Direct` or
`Seen`. So a path may pass a package function-value call only if it also passes a dependency call,
before it (`check/1418`, `check/1419`: the evaluator stops at the dependency call, so the static
pass owns what follows) or after it (`check/1387`, `check/1379`, `check/1409`). `c = apply(g)` with
`g` pure while `compress` escapes elsewhere stays clean (`check/0122`); `check/1441` keeps its one
E0263. The message follows the leg that counted.

## Errors and recovery

No new code. E0260 and E0263 keep their spans and once-per-constant reporting. Messages: the hop
through the escaped hub reads "hands a function value to a dependency, which may call `f`" when
the call hands one by content (today's text, so 1368/1369 keep theirs), and "calls a dependency,
which may call `f`, a function handed to dependency code" otherwise (`check/1386`, `check/1391`).
The hop through the taken hub reads "calls a function value, which may be `f`". With a package
error the escaped hub is gated (above), so no E0260/E0263 cascades from an error-typed value.

## Spec gaps

- **TL-11p (ruled, #541).** E as above; escaped-hub edges for dependency calls and calls with no
  signature with an `Unknown`-, function- or non-`Data`/`Json`-parameter-holding receiver or
  argument; `foreign_reach` follows a `ValueCall` that continues to a dependency call.
  Over-approximation is intended (DOC-SPEC 5 "the check is static"; INV-11). The accepted cost:
  `billing.size(billing.client())` reaches E whenever the package hands some function to a
  dependency anywhere (`check/1386`, and `check/0107` loses its `p`).
- **Choices inside the ruling** (same row): a constructor feeds E but calls nothing; a
  non-literal function-typed escape is a wildcard; a lambda's content is what its body takes as a
  value; the TL-11m gate covers the escaped hub except a path-named call handing a function.
- **Out (ruling issue #555):** a lambda's own calls and reads in E.

## Keep / flip table

Forecast; checked against the blessed diff at step 6. All under `conformance/check/`.

| Case | Now | After | Why |
| --- | --- | --- | --- |
| 0105-dependency-value-call-no-cycle | accept | keep | E = {double, step}; constructor calls nothing; lambda content is empty |
| 0107-dependency-value-call-reach-no-cycle | accept | **flip**, split | `p = billing.Mode.Fast(reads)` puts `reads` in E; `a`, `c`, `d`, `e`, `m` reach E and `reads` reads them. `p` moves to 1386; 0107 keeps the rest |
| 0108-dependency-value-call-deep-record-chain-no-function | accept | keep | `step` goes to a `fn`-typed place: E empty |
| 0117-foreign-function-in-dependency-constructor-constant | accept | keep | constructor calls nothing |
| 0118-dependency-value-call-local-dependency-value-no-cycle | accept | keep | `reads` taken, never escapes: E empty |
| 0119-foreign-dependency-value-call-pure | accept | keep | E = {double}; `compress` not taken |
| 1304, 1308–1314, 1318–1320, 1322, 1332–1335, 1337 | E0260 | keep | function handed by content (in E) or by type (wildcard); call reaches escaped hub |
| 1321, 1324, 1325–1328 | E0260 | keep | function handed to a no-signature callee or by fn-typed value: in E, or wildcard |
| 1336, 1354, 1356, 1357, 1358, 1367, 1373–1375 (Unknown flow) | E0260 | keep | function in E at its escape site; call reaches escaped hub |
| 1323, 1330, 1355 | E0199 only | keep | gate |
| 1359 | E0199 + 2 E0263 | keep | both calls hand `step` by name |
| 1368, 1369 | E0263 | keep | the foreign-reaching function is handed to a dependency somewhere (1369: `register`), so it is in E |
| 1372 | E0199 + E0263 | keep | no-signature call gated, path-named not |
| 1440, 1441 (E0263, no dependency) | E0263 | keep | no dependency value call on the path |
| 0002, 0012, 0014, 0039 (import billing) | accept | keep | no function escapes |
| (new) 0123 | — | accept | was E0260 under the all-taken hub: `reads` never escapes |

No pinned no-cycle accept (0118, 0108, 0105, 0119) flips.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| check/1380-dependency-escaped-through-if-tail | E0260 | value tail of `if` |
| check/1381-dependency-escaped-through-destructuring | E0260 | `let (h, n) = (billing.Handler(step), 1)` |
| check/1382-dependency-escaped-through-binders, 1393-…-for-binder, 1394-…-while-let-binder | E0260 each | `match`, `for`, `while let` binders (AGL has no `if let`) |
| check/1383-dependency-escaped-through-module-constant | E0260 | constant built by a constructor, read in a function |
| check/1384-dependency-escaped-through-mut-parameter | E0260 | callee fills a `mut` parameter |
| check/1385-dependency-escaped-through-function-typed-local | E0260 | fn-typed local into a constructor: the wildcard (green today through TL-11n; pins that deleting local flow keeps it) |
| check/1386-dependency-escaped-reaches-any-dependency-call | E0260 | the accepted cost (0107's `p`) |
| check/1387-foreign-constant-through-package-value-call | E0263 | `apply(g)`, `g` makes a dependency value call |
| check/1388-dependency-escaped-through-unknown-typed-places, 1395-…-option-payload, 1396-…-variant-payload, 1397-…-return | E0260 each | parameter, `Option` payload, variant payload, return of dependency type |
| check/1389-dependency-escaped-through-bounded-parameter, 1398-…-function-record | E0260 each | wildcard through a `Show`-bounded parameter and a package record |
| check/1390-dependency-escaped-through-lambda-body, 1399-…-lambda-in-constructor | E0260 each | a lambda's content: what its body takes as a value |
| check/0124-dependency-escaped-block-tail-not-wildcard | accept | a block, `if` or `match` gives its value's content, not the wildcard |
| check/1391-foreign-constant-through-escaped-set | E0263 | escaped hub with no function handed |
| check/1392-dependency-escaped-gated-by-error | E0199 only | the gate on the escaped hub |
| check/0123-dependency-call-reaches-only-escaped | accept | a dependency call does not reach a function only taken into a fn-typed place |
| check/0121-dependency-escaped-set-no-cycle | accept | dependency values through tails, binders, destructuring with E empty |
| check/0122-foreign-package-value-call-no-dependency | accept | `apply(g)` with `g` pure while a foreign-reaching function escapes elsewhere |

## Built

Departures from the design, kept:
1. A block, `if`, `match` or arm gives the content of its value (tail, branches, arms), not the
   wildcard (`check/0124`); otherwise `fn back() -> billing.Callback { by_return }` put every taken
   function into E.
2. `opaque_dependency` takes the callee node (`Target::Dependency` carries no module id) and guards
   path-named dependency callees and constructors; an escape site found through an `Unknown` type
   needs no guard, the `Unknown` is itself the opaque signal.
3. Edges sort by start, the outer call first on a tie (keeps 1318's and 1337's related spans).
4. Cases with several cycles were split one cycle per case: the escaped hub joins every such
   constant into one strongly connected set, and CN-2 reports one E0260 per set.

Blessed changes outside the new cases: 1327 and 1328 (the shortest cycle now runs through an
earlier dependency call: related span and path move), 1368 (`via_local`, `via_late_var`,
`via_field` hand no function by content, so their hop reads "calls a dependency"). `agl api`'s
graph sends every escaped call to its value hub (`api/0025`).

Fix pass (6ee802fc, b8812fd2): escape sites through a generic parameter instantiated to an
`Unknown`-holding type (`generic_escapes`, `check/1414`); E members from expected-type sites and
no-signature calls gated (`check/1415`, `check/1416`); `handing` keyed by unit (`check/1417`); one
content walker (`value_leaves`); the `foreign_reach` legs above. `opaque_dependency` guards where a
dependency member is recorded, but `Target::Dependency` carries no module id yet, so #62 step 2
adds that id and then turns the predicate into `!loaded(module)`. `check/1409`'s message now
follows the dependency route that counts.

## Review

- spec-reviewer (design, 53c5fd17): fix-then-ship — 7 MAJOR fixed in the note (escape sites widened to any `Unknown`-holding expected type; `foreign_reach` rule restated on two hub nodes; lambda content; non-`Data`/`Json` bound wording; dependency calls reach E only, per the ruling; six cases added; escaped-hop message). Lambda's own calls and reads left to ruling #555. MINOR "split `foreign_reach` into its own slice" declined: the ruling bundles it.
- spec-reviewer (review, 985adbbc): fix-then-ship — 2 BLOCKER, 4 MAJOR fixed in 6ee802fc; MINOR E0260 hop text deferred (#562); fused-SCC recorded in TL-11p
- rust-reviewer (review, 985adbbc): fix-then-ship — 3 MAJOR, 3 MINOR fixed in 6ee802fc
- spec-reviewer (review round 2, 6ee802fc): fix-then-ship — 1 BLOCKER (dependency hop before a value call) fixed in b8812fd2
- rust-reviewer (review round 2, 6ee802fc): ship
