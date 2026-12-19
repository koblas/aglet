# 842: recursive sums built by a generic @noalloc function's instance

**Implements:** DOC-SPEC 10, "Allocation contract". **Status:** built

## Scope

A generic `@noalloc` function that builds a sum over its type parameter (`Some(x)` with
`x: T`, `xs.get(0)` on a `List<T>`, `None` at `Option<T>`) builds a value of a recursive sum
when `T` is instantiated with a type such as `Chain = { value: Int, next: Option<Chain> }`.
Today no report lands anywhere (#842). This slice reports it at the call, in a marked body,
that instantiates the function. Left out, each with an issue: an instance reached through an
operator or a key's `cmp` (NA-5, NA-17; #851), and a dependency's generic function (NA-19; #852).

## Design

- **Per file, in `noalloc.rs`.** `noalloc_fn` already walks each marked body. It now also
  records, in `Facts::noalloc: HashMap<u32, Summary>` keyed by the `FnDecl`:
  - `builds: Vec<Ty>`: each settled type that `ctor_site` or `marked_std_site` judged and did
    not report, when it holds a type parameter;
  - `calls: Vec<Inst>`: each call of a marked package function with `Facts::targs`, in call
    position only (the callee of a `CallExpr`, or a method's name): the callee `Item`, its
    settled targs, and the callee span. A function named as a value is not an instance
    site: calling the value is already an NA-3 site, one root cause.
- **Per package, `noalloc::instances(env, &facts, &mut extra)`**, run in `lib.rs` after every
  file is typed, next to `inst_cycle::check`. `open(item)` is the item's builds plus, for each
  of its calls, `open(callee)` with that call's targs substituted (`ty::subst`). Each
  (function, mapped targs) is expanded once per top-level call, which cuts cycles, permuted
  ones included (`swap(b, a)`); the expansion stops at depth 32 and 4,096 type nodes, charged
  before each substitution, so a targ that doubles per call ends fast. For each recorded call, with targs θ: a
  build `b` in `open(callee)` that is not a recursive sum but whose `b θ` is one is reported
  at that call. A build already recursive before θ was reported where it became so, so one
  root cause gets one report: `g<U>` calling `pair(c, u)` reports in `g`, not at `g`'s callers.
- **The report.** `contract-allocation-forbidden` at the callee span:
  ``this call builds, in `wrap`, a value of the recursive type `Option<Chain>`, which
  allocates, and `boxed` is marked `@noalloc` ``, with the caller's attribute as the related
  note, as every other site has.

## Errors and recovery

Only `contract-allocation-forbidden`, at most one per call (the first recursive build). A
targ that is or holds `Unknown` or an error type is skipped (NA-13). Units with no `Facts`
(a dependency) give no summary, so no report.

## Spec gaps

- **NA-18, a generic instance's allocation.** The spec is silent on generics. A report in the
  generic body would reject `wrap(5)`. Reading: the body is judged as written (NA-16 stands
  for it); each call in a marked body is judged with its type arguments, through the marked
  generic functions it reaches. This amends NA-1 (a bounded call graph over marked generic
  functions now exists) and NA-16 (the type-parameter hole). Unmarked callers are not judged,
  as NA-16 does not judge `xs.get(0)` in an unmarked body: the marker covers the marked
  function's own code. Bounds: depth 32, 4,096 type nodes; past them, silent accept.
- **NA-19, dependencies.** A dependency's generic body is not typed in this package: its
  instances are not judged. Deferred (#852).

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0330-noalloc-generic-plain` | accepts | `wrap`, `first`, `wrap2`, `Cell.peek` at `Int` and `Point`; mutual recursion terminates |
| `check/0331-noalloc-generic-not-built` | accepts | recursive targ, nothing recursive built: `id`, `Ok(x)`, `List<Node>`; an unmarked caller at `Chain`; `wrap` named as a value |
| `check/1629-noalloc-generic-instance` | rejects | the issue's example: two reports, at `wrap` and `first` |
| `check/1630-noalloc-generic-through` | rejects | through `wrap2`; `Cell<Chain>.peek`; `None`; `Tree<T>` recursive only through `T`; `pair(c, u)` reported once in `g`; a callee in another file |

## Seen, not filed

- A `?` that re-wraps `Err` into a recursive `Result` is not judged as a build:
  `@noalloc fn f(r: Result<Int, Chain>) -> Result<Int, Chain> { Ok(r? + 1) }`.

## Review

- spec-reviewer (design, uncommitted): fix-then-ship — 7 MAJOR: unmarked callers dropped (reading a), per-build test, NA-1 amendment, value refs not sites, cases added; operator/`cmp` instances deferred (#851), dependencies deferred (#852); 1 MINOR (bound) named in NA-18
- spec-reviewer (review, 38fdf63f): fix-then-ship — 1 MAJOR (cycle cut on callee alone; `swap`) fixed in f83b94eb; MINOR NA-1/NA-16 rows not amended (decisions.md is add-only; NA-18 says it amends them); MINOR bound pins fixed in f83b94eb
- rust-reviewer (review, 38fdf63f): fix-then-ship — 1 BLOCKER (budget by types, not size) and 2 MAJOR (no memo, untested exits) fixed in f83b94eb; MINOR per-call re-run left, no measurement
