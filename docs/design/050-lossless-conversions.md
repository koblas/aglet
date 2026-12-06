# 050: Lossless conversions written as T(value)

**Implements:** DOC-SPEC 4 ("Numeric types", the integer std block, "Lossless conversions"), 14
(E0201, E0202, E0010), 16 (lossless conversion). Handoff notes D-43, U-38. **Issue:** #226.
**Status:** built. **Ruling:** #228, decided in DOC-SPEC rev 461

## Scope

- `T(value)`, where `T` is one of the ten prelude numeric types, type-checks to `T` for every
  lossless pair of the DOC-SPEC 4 table and for a refinement whose range fits `T`; a literal
  that does not fit `T` is E0201, and one that does is E0010 (the type goes on the binding).
- Every other numeric pair is E0202, naming the forms that say what happens to a value that
  does not fit. A conversion to the value's own type is E0010 with a safe fix.
- The interpreter runs it: a sign or zero extension is a retag of the value.
- `agl fmt` removes an identity conversion in a file that belongs to a package (CV-5).
- The std listing gains no line: `T(value)` is not a member. `prelude.agli`'s header comment
  takes rev 451's wording ("every other conversion goes through Int").
- Not in scope: conversions to refinements (`Natural(n)` keeps its E0199, VA-1), the Rust emitter
  (not built).

## Design

**Names (`scope.rs`).** A `NameExpr` that names a prelude numeric type (`AsValue::Numeric`, so
not shadowed by a package type) and is the callee of a `CallExpr` is a conversion: no E0199, and
`Resolved::conversions` records callee node → `Prim`. Used any other way (`let f = Int32`) it
keeps E0199, whose message now names `Int32(x)` for lossless conversions and the named forms
otherwise.

**Types (`types/infer.rs`, new `types/infer/convert.rs`).** `name_expr` registers a `Callee`
for a conversion callee with one positional read parameter of a fresh variable and result
`Prim(T)`, so `match_args` judges the shape (E0200 "this call does not match `Int32(value)`"
for `Int32()`, `Int32(a, b)`, `Int32(value: x)`, a `mut` marker). The `ArgList` frame records
its argument types for the call; when the `CallExpr` frame closes, `judge_conversion` takes the
argument's type:

| Argument type (refinement read as its base) | Result |
| --- | --- |
| undecided literal variable (`3`, `-3`, `1 + 2`, `2.5`) | unified with `T`: E0201 when out of range; an integer literal to a float type is E0200, as `let x: Float = 3` is (CV-7); otherwise E0010 (CV-2): its fix removes the conversion where the place already makes the literal a `T`, or writes `T` on a `let` or `var` the call is the whole value of; elsewhere no fix |
| another unbound variable | judged again once the file is typed; E0210 if still undecided |
| `Unknown` | nothing (reported where it arose), except an unannotated closure parameter nothing types (#49): E0210 |
| `Never` | nothing |
| `T` itself (not a refinement of `T`) | E0010, safe fix: the call becomes its argument |
| a lossless pair (table below), a refinement of `T`, or a refinement whose range fits integer `T` | accepted |
| another numeric type | E0202 |
| anything else (`String`, a record) | E0200 "`Int32(x)` converts a number; this is `String`" |

The call's type is `T` in every case, so nothing cascades. Lossless pairs, `lossless(from, to)`:
signed → wider signed; unsigned → wider unsigned or strictly wider signed; `Float32` → `Float`.
Bit widths: Int8/UInt8 8, Int16/UInt16 16, Int32/UInt32 32, Int/UInt64 64.

**Facts and lowering.** `Facts::conversions` maps the callee node to `(from, to)`. `lower/body.rs`
lowers the call to a new IR form `Expr::Widen { value, to: Num }` (`Num` is `Int(IntTy)` or
`Float(FloatTy)`), checked before the other callee kinds.

**`agl fmt` (`crates/agl`, `agl-check`).** `FileReport` gains `rewrites: Vec<Edit>`: the safe
edits of the typed canonical forms (today only the identity conversion). `fmt_file` looks for
the package that holds the file (the nearest `agl.toml` above it, the file under `src/` or
`spec/`), checks that package once per run, applies the file's rewrites to its text, then
formats. A file with syntax errors has no rewrites (F-16: the checker skips it). A file outside
any package is formatted as before. The edits are deletions of `T(` and `)` (or of `T` alone,
leaving parentheses, when the argument is not a primary), so the edits of nested conversions
never overlap and the formatter drops parentheses that are redundant.

**Interpreter (`eval.rs`).** `Widen` evaluates the value and retags it: `Value::Int(n, _)` →
`Value::Int(n, to)`, `Value::Float(x, _)` → `Value::Float(x, to)`. The checker guarantees the
value fits; an integer outside `to`'s range (only reachable through a type the checker left
open, #49) stops the test as not built rather than being retagged.

## Errors and recovery

- **E0202** (new, registered in `codes.rs` with explain text): span the whole call, message
  `` `Int16` to `Int8` can lose information: write `Int8.of(n)`, which returns an `Option`, or
  `Int8.truncate(n)`, which keeps the low bits ``. Integer source other than `Int` adds "(both take
  an `Int`: `n.to_int()` first)". Float targets name `n.to_float()` and `Float32.nearest(x)`;
  a float source to an integer target names `x.round()` first. No fix: each named form changes
  the program's meaning or type.
- **E0010**: span the whole call; message `` `Int32(x)` converts `x` to the type it already has
  ``; safe fix deletes `Int32(` and `)`, or only `Int32` when the argument is not a primary
  expression (name, literal, call, field, paren, index, list, tuple), so the fix never
  re-associates (`Int32(a + b).abs()` becomes `(a + b).abs()`).
- For a `UInt64` source the E0202 hint does not say `n.to_int()` (it returns an `Option`).
- One diagnostic per call: an argument that already reported keeps the call silent
  (`Unknown`), and the call is typed `T` whatever happens.

## Spec gaps

- **CV-1** Which shapes are conversions: an unqualified prelude numeric type as a call's callee
  (a package cannot redefine a prelude name, E0196). Wrong argument shape is E0200 from the
  ordinary call check, and the pair is then not judged.
- **CV-2** A literal argument: any argument whose type is still an undecided literal variable.
  A conversion of one is always E0010 (rev 461, ruling #228 item 4): the fix removes it where the
  context or the default type already makes the literal a `T` (`let x: Int32 = Int32(3)`,
  `Int(3)`), moves `T` onto a `let` or `var` of one name the call is the whole value of (`let x =
  Int32(3)` becomes `let x: Int32 = 3`), and elsewhere (`Some(Int32(3))`, an operand) is absent.
- **CV-3** A refinement argument counts by its range (rev 461, ruling #228 item 1): `Int32(b)`
  with `b: Byte` is accepted, `Int8(s)` with `s` in `0..=1000` is E0202. `Int(p)` with `p:
  Percent` converts to the base and is accepted, not E0010 (item 2).
- **CV-4** A non-numeric argument is E0200, not E0202: E0202 is a pair of numbers.
- **CV-5** E0010 for the identity conversion is reported by `agl check` per site with a safe fix,
  beside the file's one layout E0010 (amends F-2); `agl fmt` removes it by checking the file's
  package first, so its output depends on the package parsing. A file outside a package is
  formatted without types and keeps it. Ruling #228, item 6.
- **CV-6** E0202's wording per target family (above); no fix.
- **CV-7** `Float(3)`: the table says a literal converts to "any numeric type it fits", but an
  integer literal never takes a float type (`let x: Float = 3` is E0200). Kept as E0200 with a
  message naming `3.0`. Ruling issue: should an integer literal convert to a float type when it
  is exact? Ruling #228, item 3.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0112-lossless-conversions` | accepts every pair of the table, literals typed on the binding (the form the fix writes), a conversion as an argument and in an operator | D-43, CV-1, CV-2 |
| `check/1260-lossy-conversion` | E0202 for narrowing, signed → unsigned, unsigned → same-width signed, `UInt64` → `Int`, integer → `Float`, `Float` → `Float32`, `Float` → `Int` | E0202, CV-6 |
| `check/1261-conversion-literal-out-of-range` | E0201 for `Int8(128)`, `UInt8(-1)`; E0200 for `Float(3)` | E0201, CV-2 |
| `check/1262-conversion-to-own-type` | E0010 with the safe fix, `Int32(a + b).abs()` keeping parens, nested `Int32(Int32(x))` | E0010, CV-5 |
| `check/0113-refinement-conversions` | accepts `Int(p)` (`p: Percent`), a conversion in a `const` and inside a closure | CV-3 |
| `check/1264-refinement-lossy-conversion` | E0202 for refinements whose range does not fit (`0..=1000` to `Int8`, `-1..=100` to `UInt8`, `Natural` to `Int32`); `check/0113` accepts `Int32(b)` with `b: Byte` and `Int8(p)` with `p: Percent` | CV-3 |
| `fmt` CLI test in `crates/agl/tests/cli.rs` | `agl fmt` on a package rewrites `Int32(x)` to `x`, nested and parenthesised forms | CV-5 |
| `check/1263-conversion-shape` | E0200 for `Int32()`, `Int32(a, b)`, `Int32(value: x)`, `Int32("s")`; E0199 for `let f = Int32` | CV-1, CV-4 |
| `check/1071-type-as-value` | re-blessed: `Int(f)` is now E0202 | VA-1 |
| `test/0040-lossless-conversions` | runs widenings at the range ends (`Int8` -128 → `Int`, `UInt32` max → `UInt64`, `Float32` → `Float`), in a closure capture; every test function named `test_…` | interpreter |
| `check/1265-conversion-undecided-argument` | E0210 for an unannotated closure parameter converted | CV-4 (design-review BLOCKER) |
| `check/1266-conversion-literal-in-context` | E0010 for every literal conversion: removed in context (`let x: Int32 = Int32(3)`, `takes(Int32(4))`, `Int(3)`), moved onto the binding (`let a = Int32(3)`, `var b = Float32(2.5)`, nested), no fix elsewhere | CV-2 |
| `check/1267-conversion-in-misformatted-file` | the conversion E0010 beside the layout E0010, each fix alone | CV-5, F-2 |
| `check/1269-conversion-with-comment` | a comment inside the parentheses keeps them and the fix | CV-5 |

## Review

- spec-reviewer (design, e998775): fix-then-ship — BLOCKER (an undecided closure parameter converted unjudged) fixed: E0210 and an interpreter guard (#49 keeps the general gap); MAJORs: literal in context now E0010 (CV-2), F-2 amended and pinned (CV-5), CV-3 readings sent to ruling #228 with the implemented answer; MINORs fixed (hints, CV-1 text, more cases)
- spec-reviewer (review, 07ca493): fix-then-ship — BLOCKER (`Some(Int32(3))` read its own result as context, so the fix broke the program) fixed by reading the context as the call opens; MAJORs fixed: nested literal conversions in one pass, operands never E0010, the late path pinned (`Int(pick())`); MINORs fixed (`3.0` message, mode-marker case, broken-sibling CLI test), the pattern message deferred (#233)
- rust-reviewer (review, 07ca493): fix-then-ship — BLOCKER (a comment inside the parentheses was deleted) fixed: comment-safe deletion, trailing comma handled; MAJORs fixed: fixes applied whole through `diag::apply_fixes`, fmt fallbacks tested and documented; MINORs: scope-pass errors silence the judgment, interpreter guard pinned in `test/1003`, symlinks deferred (#232)
- spec-reviewer (round 2, b5eee54): fix-then-ship — BLOCKER (the inner of `let v = Int32(Int32(3))` took `T` as its context, so both went and the type changed) fixed: it inherits the outer conversion's context; operands not flagged added to ruling #228 (item 7)
- rust-reviewer (round 2, b5eee54): ship — MINOR quadratic `quiet` scan fixed (sorted earlier-pass spans); two-pass fmt for a comment before `)` deferred (#236)
- Ruling #228 (rev 461): CV-2 and CV-3 changed as ruled (literal conversion always E0010, refinements by range); the constant-trap case removed, as a literal conversion no longer reaches constant evaluation
