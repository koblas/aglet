# 938: contract-trap-forbidden

**Implements:** DOC-SPEC 5 attributes (`@notrap`) and "No-trap contract" (rev 858; D-84). **Status:** built

## Scope

`@notrap` is a known attribute on a function or a method, `agl api` prints it, and a marked body that
could raise `Assertion`, `Contract`, `Todo` or `Overflow` is error `contract-trap-forbidden` at the
operation that could. Registry entry, explain text, docs. Out of scope: which library functions are
marked (#933, unanswered: none are, NT-2) and type invariants (#937, which adds a site to this walk).

## Design

The rule is local, as for `@noalloc` (design 638): a call of a marked function is no site, since that
body is checked where it is declared. New module `types/infer/notrap.rs`, one walk over each marked
`FnDecl`, run beside `w.noalloc()`: after `finish()`, so every proof is settled. The helpers of
`noalloc.rs` that ask about a marker (`marked`, `unmarked_member`, `callee_span`, `fn_value`) move to
a shared place and take the attribute's name.

**One proof.** The walk never proves anything. An overflow is proved when `Facts` says so, by one
helper (`Facts`: is this operation on a built-in integer, and is it in `fits`) that
`lower/body.rs::overflow` calls too, so a mark is accepted only where the compiled check is dropped.

Every place either back end raises one of the four kinds, and its site:

| Raised by (`agl-interp`, `agl-llvm`) | Site here |
| --- | --- |
| `assert` | The statement. Its condition and message are not walked: it is one cause |
| `todo` | The expression |
| Integer `+ - * /` and negation not in `fits` | The operator token |
| A `requires` or `ensures` of the marked function | The clause (NT-3). It is not walked |
| A callee's `requires` or `ensures` | None of its own: a marked callee has no clause (NT-3), an unmarked one is a call site |
| Library members (`abs`, `pow`, `gcd`, `lcm`, `rand` `int`, clock and `Duration` arithmetic, `Seq.count_from`, `Trap.raise`) | The call, as every library call (NT-2); for a `Duration` or `Instant` operator, the operator token |
| `Expr::Trap`, lowering's own limits on what it builds; the no-arm `match`, unreachable once checked | None |

**Calls.** A site is a call of anything but a function or method declared `@notrap`:

1. an unmarked package function or method, a `foreign fn` (it takes no attribute, so it is never
   marked), a library function or method, `find_cause` included;
2. a function value; a call through an interface, a bound or a union. A call written on a concrete
   package type resolves to its `impl` method, and counts as marked when that is. A `defer`red call
   and a `select` arm's are calls like any other, and `a.add(b)` on `Int` is a library call;
3. an operator (`+ - * < <= > >=`) on a package type whose `impl` method is not marked, on a type
   parameter, or on a library type;
4. an f-string placeholder whose type is a package type with an unmarked `Show.show`, a type
   parameter, or a library type: at the placeholder's expression. The `impl` is looked up on the
   type as written before its refinement chain is stripped (`type Names = List<Int> len 1..=3` may
   have its own `Show`; `unmarked_member` strips first today). Type arguments are not entered: a
   marked generic `show` that shows a `T` is reported in its own body;
5. a `for` over a `Seq`: it pulls items through closures, and `count_from` can overflow. At the `for`.

Not sites: constructors, lossless conversions `T(x)`, `.value`, a refinement's `.of` (an `Option`),
`==` and `!=` (structural, a `Map`'s and a `Set`'s included), `%`, `..base`, `?`, `match`, a `for` over a range, `List`, `Set` or `Map`, a plain
placeholder, a captured binding, a constant's name (NT-7), and abandon actions (library or C code).
A call that fits none of these lists is a site: the walk fails closed.

**`Unknown`.** A value is `Unknown` after an error, or when it comes from code the checker does not see:
a dependency that did not load, or a library module it does not model (`sql.Row`). Nothing reports the
second. A call, operator (`/` and negation too), placeholder or `for` that rests on one is kept in the
file's `Facts`, and a pass after every other one reports it when the package has no other error (layout
aside): with one the package is rejected anyway, and the report could be a cascade (NT-11). That pass is
skipped when a dependency given by a path did not load: `agl check` has reported why at its entry, and
`agl api` loads no dependency (API-6), so it cannot tell.

A function literal's body is walked like the rest: the spec says "contains", and the `traps` line
counts a literal's body for its holder. No pass over generic instances (as `noalloc::instances`) is
needed: a trap that depends on a type argument comes through a bound, which is already a site.

**`traps` line.** `api/graph.rs` over-approximates: it follows a constant's initializer, and a call's
bound to every `impl`, so an accepted function could print `@notrap` above `traps Assertion`. A marked
function's node therefore takes no `Assertion`, `Contract` or `Todo`, own or joined; `foreign` still
joins. A marked function with a kept `Unknown` use, or that reaches one through marked functions, keeps
its line, since `agl api` could not judge it. For the rest this is sound because `agl api` prints nothing for a package with an error (API-7), and a loaded
dependency's bodies are checked by their own package (NA-11's reading). Callers gain from it too.

**Attribute.** `KNOWN` gains `notrap` after `budget` (table order, which the formatter follows); the
unknown-name message, `hosts`, `forbidden_place` and the no-arguments rule follow `noalloc`.

## Errors and recovery

One report per site, with the attribute as related span, no fix:
``this `assert` can trap with `Assertion`, and `f` is marked `@notrap` ``;
``this `+` can trap with `Overflow`: its result is not proved to fit `Int`, and `f` is marked `@notrap` ``;
``this `requires` clause can trap with `Contract`, and … ``;
``this calls `g`, which is not marked `@notrap` ``; ``this calls the function value `f`, which can trap, and … ``;
``this `+` calls `Money.add`, which is not marked `@notrap` `` (`` `Add.add` through the bound on `T` `` for a
bound; the same for a placeholder with `Show.show`); ``this `for` over a `Seq` runs code that can trap, and … ``;
``this calls `ops.build`, from a dependency that is not loaded, … ``. The arguments of a reported call are walked. No
report for a call of an unknown name, an operator whose operand has an error, or a value entering a refinement unproved, which is
`contract-refinement-not-proved` already (NT-4).

## Spec gaps

| Id | Question | Reading |
| --- | --- | --- |
| NT-1 | Local or a call graph | Local; the callee's body is checked where it is declared. A dependency's mark counts |
| NT-2 | Which library functions are marked (#933) | None until ruled, so each library call in a marked body is reported, `trap.raise()` with them. `raise` can raise any kind, so no ruling can mark it |
| NT-3 | The function's own `requires` and `ensures` | Each is a site. An `ensures` is never proved away (RQ-7). A `requires` is checked on entry, and an unmarked caller or a function value can make it false, so the function can raise `Contract`, as its `traps` line says. This is stricter than the text for a clause true for every argument its parameter types allow (`p: Pct requires p >= 0`): nothing proves a clause at its declaration today. The bound goes in a refined parameter type instead. So a proved `requires` at a call never decides anything: a marked callee has none. Relaxing this only accepts more programs |
| NT-4 | "Refinement checks proved away" | There is no unproved one to report: a value not proved to fit is already an error, and `.of` returns an `Option` |
| NT-5 | An `assert` that proves a later operation | The `assert` is reported, the operation is not: its proof holds. An `if` guard is the way to write it |
| NT-6 | Operators, placeholders and iteration | "Everything it calls" includes the code they run (sites 3 to 5) |
| NT-7 | A constant | Reading one runs nothing: its initializer ran at compile time, and a trap there is `type-constant-traps` |
| NT-8 | A marked function's `traps` line | Not printed, unless it rests on a dependency `agl api` does not load |
| NT-9 | `OutOfMemory`, `StackOverflow` | Outside the promise: recursion and allocation are accepted |
| NT-11 | A value whose type is not known | Its use can trap, and is reported once no other error is left to explain it |
| NT-10 | A test function | No special rule: it may be marked, and is judged like any other |

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0166-notrap-body` | accepts | overflow proved by refined parameters, by an `if` guard, for `/` and negation, a negative literal and `Int.min_value`'s literal; float arithmetic; recursion; a list literal, f-string of plain values; a marked function, method, operator `impl`, `Show` `impl` (a generic one shown at a type whose own `show` is unmarked, too); a marked function of a dependency; a generic one; a constant whose initializer calls an unmarked function; `.of`, a conversion, a newtype, `?`, `match`, `for` over a `List` and a range, `==` on records and on a `Set` whose `cmp` traps, `%`, `..base`; a literal with a proved body; an unmarked function that traps; `notrap` as an ordinary name |
| `check/1562-notrap-traps` | rejects | `assert` (and none on what it proves), `todo`, each arithmetic operator and negation, own `requires` and `ensures`, a `requires` at a call to an unmarked function though proved, a trap in a function literal, an unproved refinement entry reported once and only as `contract-refinement-not-proved`, a marked method, a `requires` true for its parameter's whole type, a test function (NT-10), no report for an unknown name |
| `check/1563-notrap-calls` | rejects | an unmarked function, a method, a dependency's function, a library function, `trap.raise()`, a foreign function, a function value (parameter, field), an interface, a bound, a union; operators on a package type, a bound and `Duration`; placeholders of a package type, of a refinement with its own `Show`, of a bound and of a library type; `defer`; `a.add(b)` on `Int`; a constant of function type; a `for` over a `Seq` |
| `check/1564-notrap-unloaded` | rejects | a dependency that is not loaded: its function called, and a method, operator, placeholder and `for` on its values |
| `check/1565-notrap-indirect` | rejects | a union placeholder, `Trap`'s and `Cancelled`'s `Show`, a library function not modelled, a literal called, `Test`'s methods; one report for a missing receiver, bound or member and a zero divisor |
| `check/1566-notrap-unloaded-uses` | rejects | the other uses of an unloaded dependency; `==`, a range and a `List` loop accepted |
| `check/1567-notrap-unmodelled`, `check/1568-notrap-unknown-after-error` | rejects | NT-11: a library type not modelled; an error in another file is the only report |
| `check/1570-notrap-dependency-indirect`, `check/1571-notrap-dependency-loaded` | rejects | NT-11: a dependency of a dependency that does not check is the only report; a dependency that loads and a layout report hide nothing |
| `api/0040-notrap` | accepts | the attribute in `api.agli` on a function and a method, no `traps` line on one that reads a constant, or calls a bounded generic, nor on its caller; `foreign` untouched |
| `api/0041-notrap-path-dependency` | accepts | a marked function that uses a path dependency, and one that calls it, keep their `traps` lines; another has none |
| `check/1569-notrap-dependency-invalid` | rejects | a dependency that does not check is the only report |
| `fmt` and `parse` | both | attribute order; `@notrap` on a type, an interface member, with arguments, and the unknown-name message |

`crates/agl-check/tests/cache.rs` gains a `far_error` run: removing `@notrap` from a callee in another
file reports its caller.

## Seen, not filed

- `fn pull(s: Seq<Int>)` with a `for` over `s` prints no `traps` line, though a trapping closure may run.

`@noalloc` accepts a call into a dependency that is not loaded: an unsound accept, filed as #952.

NT-1 to NT-11 go into `docs/decisions.md` with their pinning cases.

## Review

- spec-reviewer (design, 211321d0): fix-then-ship: 1 BLOCKER (unloaded dependency's `Unknown`), 2 MAJOR (`Show` on a refinement, type arguments of a placeholder) and 2 MINOR (NT-3 wording, messages) fixed in the note and cases
- spec-reviewer (review, 0f988f3f): fix-then-ship: 2 MAJOR (`agl api` rejected a marked call into a path dependency; a cascade after a dependency that does not check) fixed in the fix pass; no unsound accept found
- rust-reviewer (review, 0f988f3f): fix-then-ship: 3 MAJOR (untested cached facts, a scan per operand, two unpinned branches) and 1 MINOR (duplicates of `noalloc.rs`) fixed in the fix pass; 1 out of slice added to #952
- spec-reviewer (review round two, 9cd0fed1): fix-then-ship: 2 MAJOR (the same cascade one dependency further down; `agl api` rejected arithmetic proved only by a dependency's value) fixed after it, with `check/1570` and `api/0041`; no unsound accept found
- rust-reviewer (review round two, 9cd0fed1): fix-then-ship: 1 MAJOR (no case where a dependency loads, or the layout is wrong, beside an unknown use) fixed with `check/1571`
