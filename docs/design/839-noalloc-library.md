# 839: library functions marked @noalloc

**Implements:** DOC-SPEC 10 "Allocation contract" ("Library functions that never allocate are
marked `@noalloc`"); DOC-SPEC 16 open item "Which library functions are marked `@noalloc`".
**Pitfalls:** none new. **Status:** built

## Scope

Ruling #839 (2026-12-18): a `@noalloc` body still calls only `@noalloc` functions (NA-1, NA-2's
rule unchanged); library functions are marked by an explicit list, each entry carrying `@noalloc`
in the library interface text and pinned by a case. No rule by result type. This slice marks the
first list and makes the `contract-allocation-forbidden` check read the marker on a library
member. Later entries are later slices, one at a time.

Left out: library operators (`Duration + Duration`, `Instant < Instant`) stay unmarked call sites
(NA-5 as built); sized integers (`Int8` … `UInt64`) are not in the ruling's list.

## Design

- `crates/agl-check/std/prelude.agli`: `@noalloc` on the line before each listed member (the
  interface parser already accepts attributes, as `api.agli` files show).
- `std_sigs.rs`: while lowering a member, record `(owner, name)` when its declaration carries
  `@noalloc`; expose `StdSigs::noalloc(owner, name) -> bool`. An attribute other than
  `@noalloc` on a std member is ignored here (none exist).
- `infer/noalloc.rs`, `call_site`: a callee in `facts.std` whose `(owner, name)` is marked is
  not a site, with two exceptions (`marked_std_site`): a `get` whose result, as built, is of a
  recursive sum type (NA-16, as NA-10 judges `Some(c)`), and a `Map.get` whose key ordering runs
  a `cmp` not marked (NA-17; `unmarked_member` is the judgement `<` makes under NA-5, shared
  with `operator_site`). The key check also names `Map.has` and `Set.has`, so marking them
  later cannot skip it. Nothing else in the walk changes: the receiver and the arguments are still walked,
  so `[n].len()` still reports the list literal.
- `agl query` lists each std declaration's text; if that text carries the attribute it shows,
  as a dependency's `@noalloc` does in `agl api` (NA-11).

The list, intersected with the members DOC-SPEC 13 gives (NA-14):

| Owner | Marked |
| --- | --- |
| `Int`, `Float` | `abs`, `min`, `max`, `pow` |
| `String` | `len`, `is_empty` (no `get` in section 13) |
| `Bytes` | `len`, `get` (no `is_empty`) |
| `List`, `Map` | `len`, `is_empty`, `get` |
| `Set` | `len`, `is_empty` (no `get`) |
| `Option` | `is_some`, `is_none`, `or` |
| `Result` | `is_ok`, `is_err`, `or` |

`or` is the spec's spelling of the ruling's `unwrap_or`. Not marked (NA-15): `Result.ok`,
`Option.ok_or` (conversions, not queries), `has`, `first`, `last`, `contains`, `find` and other
reads the ruling does not name, and every member that takes a function (`map`, `and_then`).

Checked against both back ends: the interpreter's natives for these clone an `Arc` at most; the
LLVM emitter computes `len`/`is_empty` from the header, `get` through `agl_rt_tree_get`,
`agl_rt_bytes_get` or an in-range load into a stack slot, `pow` through `agl_rt_pow` (no heap),
and `or`/queries by tag. None allocates, so none is left off.

## Errors and recovery

No new diagnostic. A listed call is simply not a site; an unlisted library call keeps its
`this calls `T.m`, which is not marked `@noalloc`` report.

## Spec gaps

| Id | Gap | Choice |
| --- | --- | --- |
| NA-14 | The first list | As the table: the ruling's names, on the owners that have them |
| NA-15 | Reads the ruling does not name | Unmarked until a later entry adds them, one at a time with a case. `Result.ok` and `Option.ok_or` are read as conversions, not the ruling's "queries" |
| NA-16 | A marked `get` that builds an `Option` of a recursive type | A site, as `Some(c)` is (NA-10); over a type parameter not a site, as `Some(x)` is not (#842) |
| NA-17 | `Map.get` compares keys with `K.cmp` | A site when that `cmp` is not marked, or runs through a bound or a library type |

DOC-SPEC 16 candidate: section 13 does not print the `@noalloc` markers that `prelude.agli` now
carries; the list above is what section 13 should show. NA-14 supersedes NA-2's interim.

## Conformance plan

- `check/0329-noalloc-library-reads` (accept): a `@noalloc` function per owner calling each marked
  member.
- `check/0329-noalloc-library-reads` also: `Map.get` on a key whose `cmp` is `@noalloc`.
- `check/1628-noalloc-library-unmarked` (reject): `String.upper`, `List.reverse`, `Result.ok`,
  `Option.ok_or`, `Int8.abs`, `Map.has`, `Option.map` with a capturing closure; `Map.get` on a
  key whose `cmp` is not marked, a bound key and a `time.Duration` key; `List.get` and `Map.get` of a
  recursive element type. 0329 also pins `get` over a type parameter (`has_first`, #842).
- `check/1626-noalloc-allocates` re-blessed: its `List.len` and `Map.len` reports go; the
  literals beside them stay.

## Seen, not filed

## Review

- spec-reviewer (design, uncommitted note): fix-then-ship — 3 MAJOR (Map.get key `cmp`, recursive-element `get`, missing cases) and 3 MINOR (NA-2 state, DOC-SPEC 16 candidate, NA-15 reading) fixed before commit
- spec-reviewer (review, 3b5c3c03): fix-then-ship — 3 MAJOR (generic `get`, cascading tuple arm, Duration unpinned) fixed in the fix pass, the generic hole recorded in NA-16 and filed as #842 with `Some(x)`; MINOR NA-2 not rewritten (decisions are add-only; NA-14 supersedes it)
- rust-reviewer (review, 3b5c3c03): fix-then-ship — 2 MAJOR (dead tuple arm, untested arms) fixed; MINOR name guards widened to `has`, `cmp` judgement shared with `operator_site`; module-function marker dropped until one is marked
