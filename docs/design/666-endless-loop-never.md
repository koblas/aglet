# 666: an endless `for { }` is `Never`

**Implements:** DOC-SPEC 7 ("A loop with no condition", "Never", `guard`), ruling on #666
(user, 2026-12-10). **Pitfalls:** none. **Status:** built

## Scope

A `for { }` statement that no `break` leaves has type `Never`; one that some `break` leaves
keeps type `()`. A `while true { }` (condition the bare literal `true`, the form
`format-loop-condition-redundant` reports and `agl fix` rewrites to `for { }`) is typed the same
way, so the spelling never decides acceptance under `agl run`/`agl test` (D-49). So a function may end with such a loop whatever its result type, and a guard's
`else` block that ends in one diverges. `for x in xs { }`, `for i in a..b { }` and any
other `while` loop are unchanged: always `()`.

Not in scope: a diagnostic for code after an endless loop. The code registry has no
unreachable-statement code (only `match-arm-unreachable`, `select-else-unreachable`,
`call-cause-type-unreachable`), and none follows a `return` either; adding one is a spec change.
Code after the loop is accepted silently, as code after `return` is today.

## Design

All in `crates/agl-check/src/types/infer.rs`, where a statement node gets its type (the big
`match kind` that ends `_ => Ty::Unit`). A new arm for `SyntaxKind::LoopStmt` returns
`Ty::Never` when the loop has no breaking jump, else `Ty::Unit`.

"Has a breaking jump" reads `ast.parsed.loops` (`agl_syntax::loops`): find the `Loop` whose
`node == n` and test `jumps.iter().any(|&j| loops.jumps[j].is_break)`. `Loop.jumps` already
holds exactly the jumps resolved to this loop: a bare `break` in its own body, and a labelled
`break` from a nested loop that names it. A bare `break` in an inner loop targets the inner
loop and is not in the list. A `break` in a lambda inside the loop cannot act on it (the
resolver works within one function or lambda). A `break` whose label resolves to nothing has
`target: None`, belongs to no loop, and has its own diagnostic (E0063); the loop stays `Never`.
A lookup helper `Loops::by_node(n) -> Option<&Loop>` (linear scan or a map built with the
loops) lives in `agl-syntax/src/loops.rs`.

Same arm logic for `SyntaxKind::WhileStmt` whose condition kid is the literal `true` (the
check RW-4 uses), in statement position only.

**Closures (EL-3).** A closure whose result is inferred and whose body is `Never` with no
`return` value site leaves its result variable open, which today gives `type-annotation-missing`
for `fn() { for {} }` and a `spawn(fn(t) { …; for {} })`. In `finish_closure`, a result
variable still open after a `Never` body defaults to `()` (Rust's `!` fallback). An expected
type, or a `return v` site, decides it first as today.

Everything downstream works from the type: `block_type` makes a block whose last
statement is `Never` into `Never`; `missing_return` returns on `Ty::Never`; `guard_else`
accepts a `Never` block. The linearity pass already leaves `LoopStmt` only by its `break`s
(LB-7), so it needs no change. The interpreter lowers `LoopStmt` to `while true` and never types
it: no change expected, pinned by `agl-run/0009-endless-for-returns`, which runs `next_power` (a body with no tail value has never reached lowering before).

## Errors and recovery

No new diagnostic. Removed false rejects: `type-value-mismatch` (fall-off-the-end body ending
in an endless loop) and `match-guard-not-diverging` (guard `else` ending in an endless loop).
A loop with a `break` that is the last statement of an `-> Int` function still gets the same
`type-value-mismatch` as today.

## Spec gaps

- **EL-1** (supersedes the loop half of FL-2 and LB-7): `for { }` with no `break` that acts on
  it has type `Never`; any `break` acting on it, labelled from a nested loop included, makes it
  `()`. A `break` that acts on an inner loop, or that resolves to no loop, does not count.
- **EL-3**: an inferred closure result left open by a `Never` body defaults to `()`.
- **EL-1 for `while true`**: the bare-`true` form is typed as `for { }`.
- **EL-2**: no diagnostic for statements after an endless loop; none exists for statements
  after `return`. A block is still typed by its last statement only (DOC-SPEC 7), not Rust's
  any-`Never`-statement rule: `for { return 1 }` then `let x = 2` at the end of an `-> Int` body
  is still `type-value-mismatch`. Proposed spec text goes in the PR body.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0154-endless-for-never` | accepts | #666's `next_power`; endless loop as last statement of `-> Int`, `-> String`, `-> Result<…>`; an inner loop's bare `break` does not count; guard `else { for { } }` and `else { for { break outer } }`; an `if` branch and a `match` arm ending in an endless loop; narrowing after `if n < 0 { for {} }`; closures (`let spin = fn() { for {} }`, `g.spawn(fn(t) { …; for {} })`, EL-3); old workaround (`return` after the loop) and other code after it still accepted; `for x in xs` and `while` loops unaffected where they are not last |
| `check/1524-for-with-break-not-never` | rejects | `for { … break … }` last in `-> Int` is `type-value-mismatch`; labelled `break outer` from inner loop makes outer `()` (same error); `for x in xs { return x }` last is still the error; an `else` branch `{ for { break } }` used as `Int`; guard `else { for { break } }` inside a loop is `match-guard-not-diverging` |
| `check/1524-…` `after` | rejects | EL-2: code after an endless loop at the end of `-> Int` |
| `agl-run/0010-while-true-never` | runs | `while true` with no `break` ends a fn and a guard `else` |
| `agl-run/1018-while-true-break-not-never` | rejects | `while true` with `break` at the end of `-> Int` |
| `agl-run/0009-endless-for-returns` | runs | the interpreter runs a body ending in an endless loop |
| `check/1237-bare-for-not-never` | removed | its one function now accepts; moved into 0154 |
| `check/1127-guard-else-falls-through` | edited | its `while_true` function (`else { for {} }`) now accepts; replaced by `loop_breaks` (`else { for { break } }`), still rejected |

## Seen, not filed

- No unreachable-statement diagnostic after `return`, `break` or an endless loop (EL-2); a spec
  question, not a G1 blocker.

## Review

- spec-reviewer (design): fix-then-ship. MAJOR closure fallback (EL-3) and `while true` parity added; MINOR narrowing case added; MINOR stale FL-2/LB-7: superseded by the new EL rows, not edited (decisions.md merges by union)
- spec-reviewer (review, c9762f25): fix-then-ship — BLOCKER (`?` escaping through the EL-3 fallback) and 2 MAJOR fixed in cc9ea2b0; out-of-slice unsound accept #692, false reject #693
- rust-reviewer (review, c9762f25): fix-then-ship — MAJOR fallback timing and MAJOR test gaps fixed in cc9ea2b0; MINOR (`?` with a `Never` body in a let-bound closure) pre-existing, left
- spec-reviewer (review round 2, 978e7c8d): fix-then-ship — MAJOR statement-position generic call regression fixed in abeebad1
- rust-reviewer (review round 2, 978e7c8d): fix-then-ship — same MAJOR, fixed in abeebad1
