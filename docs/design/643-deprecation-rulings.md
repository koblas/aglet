# 643: Deprecation rulings (type name, context-typed inline fixes)

**Implements:** DOC-SPEC 5 (attribute table, Deprecation), 14 (diagnostic names), rev 813, as
ruled on #643 (user, 2026-12-09); DOC-NOTES D-64. **Status:** built

## Scope

1. A use of a deprecated type reports `name-type-deprecated` instead of the provisional
   `name-function-deprecated` (AT-1). No fix, as before. Same exemptions (own declaration, own
   `impl`, test files).
2. A bench without `@budget` stays `call-attribute-arguments-mismatch` (AT-3). Record only.
3. Inline migrations (`crates/agl-check/src/inline.rs`, AT-11):
   - a body with `?` or an inner `return`: no fix (already built, `blocked`);
   - the fix is **review, not safe**, whenever the body holds a context-typed value or an
     inlined argument the body uses holds one, **at every site**: the site no longer decides.
     Context-typed: a numeric literal, `[]`, `None`, a generic variant or a call of one, a
     lambda, a call without type arguments of a free or associated function whose parameters
     leave a type parameter (its own or its `impl`'s) unfixed, in the package, std or a loaded
     dependency (`blank()`, `json.decode(t)`, `Seq.empty()`), and a call into a dependency that
     did not load. AT-11's `Map.empty()` is dropped (std has none). Method calls are not
     counted. The same test applies to the body, stricter than "a literal in the body"
     (`Some(n)` gives review) and harmless;
   - otherwise unchanged: safe when every argument is pure or parameters are once in order
     (AT-4, AT-5, AT-17).

Closes #653, both bullets by condition 2 as amended: bullet 1 (`(n * m).to_int()` as
`f(7, 9)`) becomes review; bullet 2 (a call argument of a non-generic parameter) now gets the
review fix, as every site does.

## Design

- `codes.rs`: register `name-type-deprecated` (not provisional), with explain text; drop the type
  sentence from `name-function-deprecated`'s explain. `scope.rs::deprecated_type` emits it.
- `inline::plan`: `context` no longer returns `None`. A context-typed argument under a direct
  receiver (`p.recv`) also sets `context` instead of returning `None` (#653's shape).
  `applicability = Safe` iff `safe && !context`.
- **The label only.** `context` must not send a call down the `let`-binding path: the edits are
  chosen by `safe` exactly as now (inline in place when `safe`, `let` lines otherwise). So a
  context-typed call that is safe-shaped under a lambda, match arm or short-circuit right side,
  where `statement_start` gives `None`, still gets its (review) fix, inline. Condition 3 read
  literally would bind with `let` first; that fix often does not compile (`let o = Some(g())`
  is `Option<Int>`) and is lost under a lambda. AT-20, ruled on #655 (DOC-SPEC 5 condition 3, rev 815).
- Delete what has no caller left: `expected_type`, `Migration.result`, and `canon`/`canon_into`
  if unused (clippy `-D warnings`; no `#[allow]`).

## Errors and recovery

No new recovery. One diagnostic per use, as before; only the code (types) and the fix
applicability (functions) change.

## Spec gaps

AT-1, AT-3, AT-11 are ruled. New rows in `docs/decisions.md` (appended, union merge) record each
as ruled, replacing the provisional rows; AT-11's row says it replaces the "fix only where the
site fixes the expected type, else no fix" provisional, and that the widened context-typed set
and its use on the body are this implementation's reading.

- AT-20 (ruling #655): a context-typed call whose shape is safe gets a review fix inlined in
  place, no `let` lines, also under a lambda, match arm or short-circuit right side; amends
  AT-7 for that case.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/1505-deprecated-type` (expected edited) | rejects | `name-type-deprecated` on each use |
| `check/0152-deprecated-type-own-uses` (existing) | accepts | own uses exempt |
| `check/1520-deprecated-context-typed-review` | rejects | AT-11, AT-20: applicability per use: `(n * m).to_int()` as `mul(7, m: 9)` review; `fn zero() -> Int32 { 0 }` at untyped `let`, typed `let`, tail: review; typed pure args: safe; in a lambda and right of `&&`: review, inline; argument of a non-generic call: review; `[]` as direct receiver: review; generic call `blank()` and lambda as arguments: review; non-pure `Some(g())`: review, inline |
| `fix/0021-deprecated-context-typed-review` | accepts | the same fixes applied with `--review` |
| `check/1506-deprecated-no-fix` (existing) | rejects | `?` and inner `return`: no fix |
| `fix/1007-deprecated-inline-return` (re-blessed) | rejects→ now fixed | untyped `let w = zero()` gets the review fix |
| `check/1519-deprecated-no-fix-sites` (re-blessed) | rejects | AT-11 uses there now carry a review fix |
| `parse/1187-attribute-arguments-mismatch` (existing) | rejects | AT-3 |

## Review

- spec-reviewer (design, note draft): fix-then-ship — 3 MAJOR (cond 3 vs inline → ruling #655, AT-20; lambda and generic-call arguments; case did not compile) folded in before 8f691da3
- spec-reviewer (review, 5501fbf4): fix-then-ship — 1 MAJOR (generic associated functions, `Seq.empty()`) fixed in ed989838; 2 MINOR (resolution-branch cases, match-arm site) fixed
- rust-reviewer (review, 5501fbf4): fix-then-ship — 1 MAJOR (std/module branches untested) fixed in ed989838; 2 MINOR (rule decided twice, per-call allocation) fixed

## Seen, not filed

- Variant uses of a deprecated sum type (`Circle(1)`, pattern `old.Left(v)`) report nothing; AT-1's scope is the type name only.
- A qualified deprecated type from another module (`shapes.Narrow`) reports `name-type-deprecated` correctly but no case pins it.
- `agl fmt` prints the inlined `(fn(x) { x })(1)` as `fn(x) { x }(1)`; it type-checks the same.

