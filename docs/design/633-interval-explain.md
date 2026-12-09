# 633: Interval diagnostics say what was known, what was needed, and why

**Implements:** DOC-SPEC 12, "What an interval diagnostic shows" (rev 801, D-54 under U-49), and
the `agl query interval <place>` row of the DOC-SPEC 14 query table. **Pitfalls:** IMP-13 (never
guess narrower). **Status:** built

## Scope

- `contract-refinement-not-proved` (a `Fail::Int` leaf in `interval.rs` `e0700`, and the `mut`
  write-back in `infer.rs` `written_back`), `contract-divisor-zero` (`divisors`) and
  `contract-requires-violated` (`e0701`) carry **known**, **needed** and **because**, in text and
  JSON. Their headline messages are rewritten to say the gap (IX-4); fixes are unchanged.
- Out: `Fail::NoRange`, `Fail::Literal`, `Fail::Pattern` (no interval was computed; IX-3); the
  divisor in a refinement bound (`refine_decl.rs`, a declaration fault, not the interval rule).
- `agl query interval <place>` (IX-6). One new `QueryKind::Interval` variant in `main.rs`; nothing
  else there (D-55 edits the same enum).
- `crates/agl/src/guide.md` lines ~586-593 only.
- The reviewer proposed splitting the query into its own slice; kept here because the task for
  this session names it, and it is one `QueryKind` variant plus an `agl_check` entry point.

## Design

**Data (agl-syntax `diag.rs`).** `Diagnostic` gains `interval: Option<Box<IntervalWhy>>`:

```rust
pub struct IntervalWhy { pub known: Vec<Known>, pub needed: Needed, pub because: Vec<Related> }
pub struct Known { pub expr: String, pub range: Range }      // Range = (Option<i128>, Option<i128>), None = the root's bound
pub struct Needed { pub what: Want, pub by: String }          // Want::Range(Range) | Want::Clause(String)
```

`to_json` adds `known`, `needed`, `because` **only when `Some`**, so every other diagnostic's JSON is
byte-identical. `because` is not folded into `related` (no cause reported twice). `render` prints,
after the headline and before `related`/`fix`:

```
  known:    any Int
  needed:   0 or more, for `count: Natural` in `Seq.skip`
  because:  `count` is a var
            the guard on line 12 proved 0 or more
            the assignment on line 14 ended it
```

**Provenance is worked out when the diagnostic is built, not in the prover.** `Tiv`, `Val`, the
memos and acceptance are untouched; nothing runs on the success path. `known` is the interval the
prover already computed for the leaf (never recomputed: IMP-13). A new `Prover::explain(leaf) ->
Vec<Related>` walks the leaf:

- A local name: its **base** cause first, the same source `binding()` used: an immutable `let`'s
  initializer (span: initializer, with its interval), a parameter's declared type, a `for` range,
  a `match` arm. A `var` or `mut` parameter cites its declared or inferred type ("`x` is a var of
  type `Int`"), never its initializer, because `binding()` gives it its type's range (DOC-SPEC 12,
  the `var` row). A constant: "the constant `c` is 100".
- Then the narrowing trace. `narrow` takes an optional trace sink (`Option<&mut Vec<Related>>`),
  so the same walk that computed the interval names its sources. The sink only receives text;
it never feeds `facts`, so `known` cannot come out narrower than the prover's (IMP-13). Sources: each live guard ("the guard on
  line L proved R", span: the condition). Only when tracing does it also read a **dead** guard's
  fact, to say "the guard on line L proved R" followed by the ender. `last_change` returns the
  whole `Change` (`Live::After(Option<Change>)`), so the ender names its kind and span: an
  assignment, a `mut` call, a change inside the guard's own condition (VN-2). The loop and
  `defer` breaks in `narrow` add "the loop on line L changes `x`, so a fact from before it does
  not hold inside" / "a deferred call reads `x` at block exit". `Live::Never` gets no cause: a
  function literal that changes the `var` is E0420, so no interval diagnostic reaches it.
- A read cites at most 4 guards and arms, nearest first, then "… and N more"; only the nearest
  dead guard, with its ender; a source that leaves the interval unchanged is not cited (IX-11).
- Any other leaf (`a + b`, a call, a field): one cause "`a + b` is computed from its operands",
  "`f` returns `Int`", or "field `p.x` has type `Int`", then the causes of each local name read
  in it, in source order, at most 3 names (IX-8).
- **Spans stay in the diagnostic's file** (IX-7). `Related` has no file, so a cause whose source
  is in another file (a constant, a function's result type, a field's declaration) takes the
  span of the expression here that reads it, and its text names the other place ("the constant
  `limit` (src/other.agl, line 3) is 100").
- **`requires`**: `e0701` gets the argument nodes too. `known` has one entry per parameter the
  clause reads, `because` the causes of each argument, in parameter order. A clause that reads no
  parameter has empty `known` and the one cause "the clause reads no parameter".

**Needed** comes from the site: `sites()` gives the value node; its parent says the position. A
call argument whose callee resolves names the parameter: "for `count: Natural` in `Seq.skip`". An
annotated `let`/`var`: "for `let x: Natural`". Otherwise "for `Natural`". For a refinement chain
the range is that of the level blamed, as the headline names it (IX-9). Divisor: clause
`!= 0`, "for a divisor". `requires`: the clause text, "for the `requires` of `f`"; `known` is one
entry per parameter the clause reads.

## Errors and recovery

No new diagnostic or code. Each emitter still emits one diagnostic per root cause; taint rules
(IV-19b) and `covered` are unchanged. `explain` is total: an unresolved node yields no cause, never
a panic; walks are bounded by `MAX_LOOK`.

## Spec gaps

- **IX-1** JSON shape: `known` `[{"expr","range"}]`; `needed` `{"range"|"clause", "for"}`;
  `because` `[{"span","message"}]`. Ranges in AGL syntax: `0..=9`, `0..`, `..=9`, `..` (any),
  `5..=5`.
- **IX-2** Text words: `any Int`, `0 or more`, `at most 9`, `1 to 9`, `5`. One cause a line (the
  spec example joins them into prose; lines keep each span's cause separate and diffable).
- **IX-3** Only `Fail::Int` carries the fields. `NoRange` has no needed range; `Literal` and
  `Pattern` are not integer intervals. The divisor in a refinement *bound* (`refine_decl.rs`,
  `type R = Int in 0..=(10 / 0)`) is a declaration fault with a literal divisor, not a value the
  interval rules computed: no fields either. Pinned by 1514 and by 1371's bound if present.
- **IX-4** Headline, from known against needed: `` `x` may be negative `` (needed starts at 0),
  `may be less than N`, `may be more than N`, `may lie outside R`; when known lies wholly outside,
  `is always negative`, `is always less than N`, `is always more than N`, and `` `x` is N `` for a
  single value. "this value" for a compound leaf. Divisor: `` the divisor `d` may be zero `` /
  `is always zero`. `requires`: unchanged.
- **IX-5** `mut` write-back: known = the written type's range, because = the `mut` call or
  `mut self` receiver. Pinned by rebless of check/1370.
- **IX-7** A cause's span is always in the diagnostic's file; one from another file uses the
  reading expression's span and names the other place in its text.
- **IX-8** A compound leaf cites at most 3 local names, in source order.
- **IX-9** `needed` for a refinement chain is the blamed level's range (the one the headline and
  `clamp` fix name).
- **IX-10** Departure from DOC-SPEC 12's printed example: one cause per line, not prose
  (candidate for DOC-SPEC 16).
- **IX-6** `<place>` is `path:line:col` (path as diagnostics print it, 1-based, columns in
  Unicode scalars as diagnostics count them). It names the smallest expression of integer type
  inside a function body (lambdas included) whose span contains the point; a place outside any
  body (a constant, a `requires`, a bound) is a usage error. `known` is a one-entry list, as in
  the diagnostic. Output: `<path>:<range>
  \`expr\`` then `known:` and `because:` lines; `--json` is one object, keys sorted, with `span`,
  `expr`, `known`, `because`. A malformed place, a file not in the package, or no integer
  expression there is a usage error (exit 2, as QY-5); a package that does not check prints its
  diagnostics (exit 1). New public API `agl_check::query::interval(src, path, line, col)` runs the
  checker and the prover of the enclosing function.

## Conformance plan

Check cases pin JSON; text is pinned by query cases whose package fails to check (it prints
diagnostics as text).

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| check/1504-interval-why-declared | rejects | parameter's declared type |
| check/1505-interval-why-initializer | rejects | `let` initializer |
| check/1506-interval-why-guard | rejects | live `&&` guard proves 0 to 9, needed 0 to 5 |
| check/1507-interval-why-assignment | rejects | spec example: guard ended by assignment, var's type as base |
| check/1508-interval-why-mut-call | rejects | guard ended by a `mut` call |
| check/1509-interval-why-loop | rejects | loop changes the var |
| check/1510-interval-why-divisor | rejects | divisor may be zero / always zero |
| check/1511-interval-why-requires | rejects | one, two and no parameters read |
| check/1512-interval-why-headlines | rejects | IX-4 headlines; compound, call and field leaves; constant |
| check/1513-interval-why-narrowing-forms | rejects | `defer`, `match` arm (Live::Never has no reachable source without E0420: unit test if any) |
| check/1514-interval-why-no-fields | rejects | NoRange and Literal: no `known` |
| check/1370 (rebless) | rejects | `mut` write-back, argument and `mut self` (IX-5) |
| check/0151-interval-why-guard-holds | accepts | same guards prove the range: nothing |
| query/0012-interval-guard, 0013-interval-json, 0014-interval-unicode | accepts | text, JSON, scalar columns |
| query/1005-interval-bad-place, 1006-interval-no-int, 1008-interval-not-in-package, 1009-interval-outside-body | rejects | usage errors (exit 2) |
| query/1007-interval-check-error, 1010-interval-check-error-divisor-requires | rejects | text form of all three codes |

Existing check cases for the three codes are reblessed (new fields and headlines).

## Seen, not filed
- The DOC-SPEC 12 example lists the `.of` fix before declaring the type, the reverse of VN-7's order.

## Review

- spec-reviewer (design): fix-then-ship — 6 MAJOR fixed in this revision (cases, var base,
  `requires` because, cross-file spans, recorded choices, missing cases); split proposal declined.
- spec-reviewer (review, d83f60b6): fix-then-ship — 2 MAJOR (bound past root, method callees) fixed in eabcfd11; 3 MINOR fixed
- rust-reviewer (review, d83f60b6): fix-then-ship — 3 MAJOR (guard cascade, non-integer causes, untested branches) fixed in eabcfd11; 1 MINOR deferred (#644), 1 fixed
- spec-reviewer (round 2, 6f98876b): fix-then-ship — 1 MAJOR (IX-11 cites redundant or unrelated guards) deferred (#645)
- rust-reviewer (round 2, 6f98876b): ship
