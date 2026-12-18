# 638: contract-allocation-forbidden

**Implements:** DOC-SPEC 10 "Allocation contract", DOC-SPEC 5 attributes (`@noalloc`). **Status:** built

## Scope

A function or method marked `@noalloc` whose body allocates is error
`contract-allocation-forbidden` (old code E0730). Registry entry, `docs/diagnostic-names.md` row,
the check, cases, and the docs pages that say the body is not checked (`docs/language/functions.md`
~341, `docs/language/tests.md` ~516, `docs/language/keywords.md`). Out of scope: run-time `allocs`
figures and `@budget`; which library functions carry `@noalloc` (ruling #839, NA-2).

## Design

The spec's list is local: "These allocate: building or growing a `List`, `Map`, `Set`, `String`
or `Bytes`; a closure that captures; a value of a recursive sum type; and a call to a function not
marked `@noalloc`." A call to a marked function counts as not allocating: its own body is checked
where it is declared. So no call graph: one walk over each marked body (NA-1).

- Where: a new `crates/agl-check/src/types/infer/noalloc.rs`, run once per `@noalloc` function or
  method when its body's types are settled (the attribute via `Ast::attribute(fn, "noalloc")`).
- Allocation sites, each reported at its own span:
  1. a `List` literal, empty included (NA-4). `Map` and `Set` have no literal: they are built
     by library calls (`Map.from`, `Set.from`), which site 5 reports;
  2. an f-string with at least one placeholder. `String` has no `+` (`foreign-string-plus`), and
     `Bytes` are built by library calls;
  3. a function literal that captures a binding from outside it, each such literal, nested ones
     included (`res.captures` keys a binding only to its outermost closure, so the walk computes
     each literal's captures itself);
  4. a variant constructor, call or bare, nullary included, whose value's type *as built* is a
     recursive sum type: the instantiated sum type reaches itself through any payload, record
     field, tuple, `Option`, `Result`, `List`, `Map`, `Set` or other sum (NA-10). Prelude
     constructors count: `Some(n)` building an `Option<Node>` where `Node` holds an
     `Option<Node>` is a site. A record constructor is not a sum value and is not a site;
  5. a call whose target is not a function or method declared with `@noalloc`: every library
     function and method (NA-2), a call through a function value (NA-3), a call through an
     interface or a generic bound (NA-5), and an overridable operator (arithmetic, ordering)
     that dispatches to a user impl method not marked `@noalloc` (NA-5). A dependency's
     `pub fn` declared `@noalloc` counts as marked (NA-11);
  6. a `for` over a `Seq` (DOC-SPEC 13: each traversal of a chain allocates) (NA-9).
- Not allocations: plain string literals and block strings (built at compile time), record and
  non-recursive variant construction, built-in arithmetic and comparison on numbers, `Bool` and
  `String`, `==` and `!=` (structural, not overridable, DOC-SPEC 6), `?`, `match`, a `for` over a
  `List`, `Set`, `Map` or range, a call of the function to itself or to any marked function,
  numeric conversions, a newtype's constructor and its `.value`, a refinement's `.of` (NA-12),
  and the trap path: `todo`, an `assert`'s message, trace recording (TR-8, NA-8).
- Inside a function literal in a marked body: site 3 judges the literal itself; its body is walked
  like the rest (it runs only if called, and calling a function value is site 5 anyway, but a
  literal passed to a marked function may run).
- Message: ``this <site> allocates, and `f` is marked `@noalloc` ``, with the attribute as related
  span; for a call: ``this calls `g`, which is not marked `@noalloc` ``. No fix.

## Errors and recovery

One report per site: each is its own root cause, and a reader needs every one to make the
function `@noalloc`. A call is one site: its arguments are judged on their own, not again as part
of the call (`Map.from([])` is two sites: the literal and the call). A body with type errors still
gets the walk; a node whose type is unknown, a call whose target did not resolve, and a literal
already reported as `closure-resource-capture-forbidden` or `closure-capability-capture-forbidden`
are not reported (no cascade from an earlier error). The marked function's `requires` and
`ensures` clauses are walked like the body (NA-7).

## Spec gaps

| Id | Question | Reading |
| --- | --- | --- |
| NA-1 | Transitive or local | Local: a call to a marked function counts as not allocating; the callee is checked at its own body |
| NA-2 | Which library functions are `@noalloc` (DOC-SPEC 16 open item) | None until ruled (#839): every library call in a marked body is reported. Reversible |
| NA-3 | A call through a function value | Allocates: a function type carries no marker |
| NA-4 | An empty list literal | Allocates: it builds a value of the type |
| NA-5 | A call through an interface or a generic bound, or an overridable operator on a user type | Allocates unless the call resolves statically to a method declared `@noalloc`. `==`/`!=` are structural and never a site |
| NA-6 | Many sites in one function | One report per site: each is its own root cause |
| NA-7 | Contract clauses of a marked function | Walked: `agl test`, `run` and `build` check every clause, and `--release` keeps `requires` on `pub` functions (DOC-SPEC 12), so a clause runs on calls |
| NA-8 | Traps, `todo`, an `assert`'s message, trace recording | Not walked: built only on the way to a trap (DOC-SPEC 9, TR-8), and a trap ends the task |
| NA-10 | "A value of a recursive sum type" | Judged on the instantiated type being built, prelude sums included, nullary variants included (the spec says a value, not a payload). Recursion through `List` counts |
| NA-11 | A dependency's `pub fn` marked `@noalloc` | Counts as marked: the attribute is part of its API (`agl api` shows it) |
| NA-12 | Conversions, newtypes, refinements | Not sites: a numeric conversion, a newtype constructor and `.value`, and a refinement's `.of` are language forms on a value, not library calls; their results hold no new storage |
| NA-9 | Iteration | A `for` over a `Seq` allocates (each traversal does, DOC-SPEC 13); over a `List`, `Set`, `Map` or range it does not |

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0327-noalloc-body` | accepts | arithmetic, comparisons, `==` on a record holding a list, record and non-recursive variant build, `Some` of a non-recursive type, match, string and block-string literals, recursion, a call to a marked function and a marked method, a non-capturing literal, `for` over a `List`, `Set`, `Map` and a range, `todo`, `assert` with an f-string message, `Err` and `?`, a conversion, a newtype and `.value`, a refinement `.of`, a clause with no allocation, an unmarked function that allocates |
| `check/1627-noalloc-bound-operator` | rejects | `+` through a `T: Add` bound; a literal capturing `self`; no recursive-sum report on a type already `type-instantiation-unbounded` |
| `check/0328-noalloc-marked-operator` | accepts | `+` whose `impl Add` method is `@noalloc`; `Some(Some(n))` is not recursive |
| `check/1626-noalloc-allocates` | rejects | each site kind once: an empty list literal, `Map.from` (a library call holding a list literal: two sites), an f-string and an `f"""` block, a nested capturing literal (two sites), a recursive variant (binary, nullary, mutually recursive pair, generic `Tree<T>`, `Some` of a recursive record's `Option`, recursion through `List`), a `requires` that allocates, capturing literal, recursive variant, library method (`xs.len()`), unmarked package function, function value call, interface call, user operator, `for` over a `Seq`; one report per site, the argument of an unmarked call reported on its own; no second report for a call to an unknown name or a capture already `closure-resource-capture-forbidden` |

## Seen, not filed

- The call message names a method by its receiver expression (`self.b`) rather than `P.b`.
- The `agl explain` example for an earlier diagnostic puts `@noalloc` inline before `fn`.
- A file of 1,800 record types with 60 `Option` fields each takes 96 s to check, with or without `@noalloc`; not this slice.

NA-1 to NA-13 go into `docs/decisions.md` with their pinning cases.

## Measured before review

`@noalloc` bodies in the suite: `check/0029-impls` (`measure`, body `{ 0 }`, a clause: accepted
under NA-7) and `api/0036-deprecated-body-shown` (`fast`, `{ n }`, accepted; `Money.double` calls
the unmarked `twice`, newly rejected). That case pins how `agl api` shows a deprecated body, not
allocation, so `twice` gains `@noalloc` there and its blessed output is re-read. Docs snippets with
`@noalloc` (`functions.md`, `keywords.md`, `tests.md`, `grammar.md`) are re-run by the docs tests;
any that turn red get a body that does not allocate or a shown diagnostic.

## Review

- spec-reviewer (design, 8681a057): fix-then-ship — 8 MAJOR (non-existent String `+` and Map/Set literals, `==` structural, recursive sums judged as built, conversions/newtypes/refinements, assert message, dependency markers, clauses walked, missing cases) and 2 MINOR (nested captures, Set/Map iteration) fixed in the note and cases
- spec-reviewer (review, 8c33b04a): fix-then-ship — 2 MAJOR (library-type operators, keywords.md) fixed in a34262f0/4ae84ec8; 1 MINOR (coverage) fixed
- rust-reviewer (review, 8c33b04a): fix-then-ship — BLOCKER (exponential `recursive_sum`) and 2 MAJOR (coverage, dead arms) fixed in a34262f0; 1 MINOR (outer-literal suppression) recorded in NA-13
- rust-reviewer (review round 2, a34262f0): ship — 2 MINOR (size and step caps) deferred to #840
- spec-reviewer (review round 2, a34262f0): fix-then-ship — 1 MAJOR (size cap false accept on a >64-node type argument) open after round two, deferred to #840
