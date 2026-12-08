# 601: explicit range ends, ranges over every integer type, loop-name interval

**Implements:** DOC-SPEC 1 (operators), 2 (`Range`, `for` header, range pattern), 4 (range types
over any integer type), 7 ("Ranges", "Integer types in ranges", loops table), 12 (interval of a
loop name), 14 (E0023 suggestion; names). Notes D-47, D-48. **Pitfalls:** IMP-6, IMP-13.
**Status:** built

## Scope

Delivers the ruling on #601 (spec rev 557):

1. Lexer: new token `..<` (`Punct::DotDotLt`). `..<` always lexes as one token; `..` followed by
   `<` is never valid otherwise, since ranges are not values.
2. Parser: `..<` and `..=` take both bounds in a `for` header and a pattern, and an upper bound in
   a refinement (lower bound optional there before `..<`/`..=`, as today). Bare `..` is legal only
   in a refinement, after a lower bound, with no upper bound (`Int in 0..`). A bare `..` with an
   upper bound is `syntax-range-end-ambiguous` (R-7, R-8 for the one-bound forms).
3. Checker: bounds typed by the four rules of DOC-SPEC 7; new `type-range-bounds-mismatch`; loop
   name has the bounds' type; loop name's interval (DOC-SPEC 12); a range type with no upper bound
   takes the base type's `max_value`.
4. Interpreter: `for` over `..=` never computes the value after the end (it already counts in
   `i128`; the case pins it, including `UInt64.max_value`).
5. Rewrite every two-bound `a..b` in `.agl` sources, Rust test strings, conformance cases, the
   user-facing docs (`README.md`, mkdocs pages under `docs/`) and `crates/agl/src/guide.md` to the
   explicit form. The guide teaches `..<`/`..=` and the index loop of #601. Historical records
   (`docs/design/*.md`, existing `docs/decisions.md` rows) are left as written.
6. `foreign-c-for-loop` (E0023) suggests `for i in 0..<n`. Every message, explain text and
   comment in `crates/` that shows a two-bound `..` is rewritten.
7. Both names in `codes.rs` (with `agl explain` text) and `docs/diagnostic-names.md`.

Out of scope: `Seq.range`/`Seq.count_from` over sized types (spec gap, DOC-SPEC 16); float and
other non-integer range refinements keep their typing (only the end-marker syntax applies);
changing g1/tasks workarounds (they stay valid; G1T-1 is superseded by a new row).

## Design

- **Syntax tree.** `ForStmt`, `RangePat` and `Range` keep their shape; the operator token is now
  one of `DotDotLt`, `DotDotEq`, `DotDot`. A bare two-bound `..` parses as if it were `..<` for
  everything downstream (lowering sees `inclusive = false`), after the diagnostic.
- **`syntax-range-end-ambiguous`** (error, provisional = false: the spec names it). Span: the `..`
  token. Message names both forms. One safe fix: replace `..` with `..<` (D-47: the fix assumes the
  end was left out). Raised in one helper shared by `stmts::for_stmt`, `patterns` and
  `items::range`. `agl fix` picks it up as a safe fix with no new plumbing.
- **Bound typing** (`agl-check/src/types/infer.rs`, the `ForStmt` arm and the refinement/pattern
  range code). A bound "is a literal" when it is an integer literal or `-` applied to one.
  - `for`: if exactly one bound is a literal, infer the other with no expectation and check the
    literal against its base type **only when that base is an integer type**; if both are
    literals, `Int`; if neither, infer both, read each at its base type, and compare. A
    non-integer bound stays `type-value-mismatch` (E0200), once, at that bound.
  - Different base integer types → `type-range-bounds-mismatch` at the second bound's span, with
    a secondary label on the first. Fix, `review` applicability: wrap the narrower bound as
    `T(value)` when DOC-SPEC 4's lossless table allows it (by base type); no fix otherwise
    (e.g. `Int` vs `UInt64`, `Int8` vs `UInt8`). Not `safe`: D-48 lists "widening mixed bounds without being asked"
    as rejected, and the wider loop name can change other typing.
  - Loop name type: the bounds' shared **base** type (rule 1 reads a refinement at its base).
    `loop_element` returns it instead of `Int`.
  - Pattern: bounds are literals checked against the matched value's base type (E0201 when out of
    range). Already works for sized types; the case pins it.
  - Refinement: the bounds are read at the base type, as today: a literal bound that does not fit
    is E0201, and a constant bound of another type is `type-value-mismatch` (E0200), no fix (R-4).
    `type-range-bounds-mismatch` is raised only in `for` headers, the one site where neither bound
    is anchored to a known type.
- **Literal out of range**: `type-literal-unrepresentable` (E0201) at the literal, from the
  existing expect-type path. No new code.
- **Loop-name interval** (`infer/interval.rs::binding`): new arm for a `ForStmt` parent whose
  header is a range: `lo = low(ivt(start))`, `hi = high(ivt(end))` under `..=`, `high - 1` under
  `..<`, then `fit` into the loop name's type range. If `hi < lo` the body never runs; use the
  type's full range (IMP-13: never guess narrower when the rule gives nothing usable). The loop
  name is immutable, so narrowing inside the body works as for a `let`.
- **Open refinement end**: `range_ends` (`lower/mod.rs`) uses the base type's `max_value` (`Int`
  max for `Int` and its refinements, `UInt64` max for `UInt64`, ...).
- **Interpreter** (`eval.rs` `ForRange`): already `i128` and `i < hi || (inclusive && i == hi)`;
  keep, and make the loop value carry the bounds' type (from the checker), not the literal's.

## Errors and recovery

| Code | Where | After it |
| --- | --- | --- |
| `syntax-range-end-ambiguous` | bare `..` with an upper bound | parsed as `..<`. N-1 stops the checker for a package with syntax errors, which is what keeps the output to this one report |
| `syntax-range-bound-missing` (existing) | `..<`/`..=` with no upper bound, any site; any missing bound in `for`/pattern | as today |
| `type-range-bounds-mismatch` | two bounds of different base integer types | loop name takes the first bound's type; no E0200 cascade |
| `type-value-mismatch` (existing) | a non-integer bound | once, at that bound; a literal other bound is not checked against it |
| `type-literal-unrepresentable` | literal bound outside the type | bound treated as typed; no second diagnostic |

## Spec gaps

- **R-1.** Loop name type when bounds are refinements: the base type (rule 1). Interval carries
  the refinement facts. Pin: `check/0125-range-every-integer-type`.
- **R-2.** Loop-name interval when the end's high is below the start's low: the type's full range
  (body never runs; IMP-13). Pin: `check/0125-range-every-integer-type`.
- **R-3.** `type-range-bounds-mismatch` fix is `review`, applied to the narrower bound by base
  type. Pin: `check/1489-range-bounds-mismatch`.
- **R-4.** Refinement bounds stay anchored to the base type: a constant bound of another integer
  type is `type-value-mismatch`, with no fix (a `T(v)` bound would not fold, TL-11b, and rule 3
  speaks of two bounds of different types). Pin: `check/1489-range-bounds-mismatch`; accepting
  `check/0048-refinement-constant-bounds`.
- **R-5.** `..<`/`..=` with no upper bound in a refinement is `syntax-range-bound-missing`, the
  message pointing at `a..`. Pin: `parse/1184-range-explicit-end-missing-bound`.
- **R-6.** `-` applied to an integer literal counts as a literal bound for rule 2. Pin:
  `check/1491-range-literal-out-of-range`.
- **R-7.** `..10` in a refinement (no lower bound, bare `..`, upper bound) is
  `syntax-range-end-ambiguous` with the fix to `..<10`. DOC-SPEC 14 says "between two bounds",
  but the grammar (DOC-SPEC 2) rejects `..10` and the cause is the same missing end marker. `T in
  ..` with neither bound stays legal (decision SR-G2f; about 20 cases refine a type parameter that
  way, and no bound can be written over a generic base): it has no upper bound, so no end to mark,
  which is all the ruling's checklist asks. Pin:
  `parse/1183-range-end-ambiguous`, `parse/1184-range-explicit-end-missing-bound`.
- **R-8.** `for i in ..n` (and a pattern `..9`): `syntax-range-bound-missing` alone; the missing
  start is reported, the bare `..` is not reported again. Pin: `parse/1184-…`.
- Supersedes T-18 and G1T-1; amends F-12 and F-31 to name `..<` beside `..`/`..=` (new rows, old
  rows kept).

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `parse/0056-range-explicit-end` | accepts | `..<`, `..=` in `for`, pattern, refinement; open `0..`; `..=10` lower-bound-free refinement |
| `parse/1183-range-end-ambiguous` | rejects | `syntax-range-end-ambiguous` once each in `for`, pattern, refinement |
| `parse/1184-range-explicit-end-missing-bound` | rejects | `syntax-range-bound-missing` on `0..<`, `0..=` in a refinement (R-5) |
| `fix/0010-range-end-ambiguous` | rewrites | safe fix `..` → `..<` at all three sites |
| `fmt/1061-range-exclusive-spacing` | rejects (not canonical) | `0 ..< n` → `0..<n`; `len ..<64`, keyword `false..<true` per F-31 |
| `check/0125-range-every-integer-type` | accepts | #601 program; `0..<10` proves `Int in 0..<10`; `1..=n` proves `Positive`; `UInt8`, `Int16`, `UInt64` bounds; literal takes other bound's type; `Byte`+`Int` and two `Byte` bounds give `Int` (R-1); `UInt8 in 1..` exhaustive over `1..=255` |
| `check/1489-range-bounds-mismatch` | rejects | `type-range-bounds-mismatch` with fix (`UInt8`/`Int32`, `Int`/`Int16`) and without (`Int`/`UInt64`); refinement constant is E0200 (R-3, R-4); `0..<s`, `s: String`, one E0200 |
| `check/1490-range-loop-interval-not-proved` | rejects | start `-1` or an `Int` param; `0..=10` not below 10; `5..<0` gives the type's range, not `Natural` (R-2) |
| `check/1492-range-loop-name-type` | rejects | two literals give `Int` (E0200 into `UInt8`); `UInt8` bounds give `UInt8` (E0200 into `Int`) |
| `check/1493-range-pattern-coverage` | rejects | E0107: `..<` pattern leaves 128 out; open `UInt8 in 1..` ends at 255 |
| `check/1491-range-literal-out-of-range` | rejects | `type-literal-unrepresentable` in `for` (`x..=300`, `x: UInt8`; `-1..<x`), pattern, refinement |
| `test/0080-range-loop-ends` | runs | 256 passes over `UInt8` full range; `UInt64.max_value..=UInt64.max_value` once; empty when start past end and when equal under `..<`; bounds evaluated once |
| existing `parse/1013-c-style-for`, `check/1025-foreign-idiom-names` | rejects | E0023 suggests `for i in 0..<n` (reblessed) |

## Seen, not filed

## Review

- spec-reviewer (design, note draft): fix-then-ship — 5 MAJOR fixed in the note and cases before code (no `Int64`; R-4 narrowed to E0200; one E0200 for a non-integer bound; R-7/R-8 for one-bound forms; cases that can fail for `..<` end, two-literal `Int`, open end, pattern `..<`, R-1, R-2); 2 MINOR taken (F-12/F-31 rows, N-1 row)
- spec-reviewer (review, 7f991ee4): fix-then-ship — 4 MAJOR: decision rows written (RG-1..RG-14), `..<`/`..=` continue a refinement line (RG-13), lossless fix counts a refinement by its range (RG-3), `T in ..` grammar conflict filed as ruling #609; 2 MINOR fixed — all in ce847167
- rust-reviewer (review, 7f991ee4): fix-then-ship — 1 MAJOR regression (open-typed bound, RG-14) and 2 test-gap MAJOR fixed in ce847167 (check/1494, fix/0011, 0125/1490 additions); 3 MINOR fixed (dead branch, `Punct` range helpers, continuation pinned)
