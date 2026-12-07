# 437: overflow-check elision and `agl query overflow`

**Implements:** DOC-SPEC 4 (Overflow: "Where the interval rules in section 12 prove that a result
fits, the check is not emitted." and "`agl query overflow <fn>` lists each operation in a function
that keeps its check."); DOC-SPEC 12 (Interval rules); DOC-SPEC 14 (`query overflow <fn>` row;
exit status). **Pitfalls:** IMP-13 (intervals sound), IMP-25's wording (a query may over-list,
never miss). **Issues:** #437 (IV-24). **Builds on:** designs 058, 286, 436. **Status:** built

## Scope

- The checker records, for each built-in integer `+ - * /`, prefix `-` and `abs` call, whether the interval
  rules prove its result lies in its integer type's range. The IR carries it as `Overflow::Proved`; the
  interpreter skips the range check (`fit_int`) for a proved operation.
- `agl query overflow <fn>`: the first `agl query` subcommand. Lists every operation of `<fn>`
  that keeps its check.
- Left: `pow`, `gcd`, `lcm` and any other std integer member that can trap `Overflow` keep their
  check: DOC-SPEC 12 has no interval rule for them. The query lists them all, which is sound.
  Other `agl query` kinds are not built.

## Design

**Which sites.** A `BinExpr` with `+ - * /` and a `PrefixExpr` `-` whose operands are built-in
integers (lowered to `Expr::Binary` / `Expr::Unary`, not an operator-interface call). `%` cannot
overflow (|r| < |b|, computed in `i128`) and is never listed; its run-time path is unchanged.
`Builtin::Arith` method forms, `laws.rs` and `mono.rs` builders are `Checked` (never proved).

**Proof** (`interval.rs`). The prover keeps the *unclipped* mathematical interval of each site
before `fit` meets it with the range (`raw: HashMap<u32, Iv>`), recorded only in the normal mode
(not while `widen` is set) and only when the operation was computed: a site past `MAX_NEST`, one
whose operand has no interval, or a division whose `Iv::div` fails gets no entry. A site is
proved when it has a raw entry, it is not tainted, and the raw interval lies inside its type's
**root** range (`node_root`, the integer type's own range, not a refinement's). Division is
proved the same way: `MIN / -1` gives `MAX + 1` in the mathematical interval, outside the root
range, so a site whose dividend can be `MIN` and whose divisor can be `-1` keeps its check. A
negated literal is a point and is proved when it fits (`-128` at `Int8`). `abs` (`call()`):
its raw interval is the one the `a.abs()` rule computes before `fit`; proved when it lies in the
root range (operand excludes `MIN`). `Iv` arithmetic saturates at the `i128` bounds, so a product
past `i128` (`UInt64.max * UInt64.max`) reads as not fitting, never as wrapped.

Operand intervals are the ones the prover already uses. They are met with each operand's range;
that is sound because (a) a kept check traps rather than wraps, so a result met with its root
range holds every value that survives, and (b) a node whose type is a refinement (a parameter,
field, call result or `var`) only ever holds a value of that refinement: every value entering a
refinement is proved (E0700) or checked (`R.of`, decode), and a refinement whose bound has an
error taints (IV-19c), which blocks a proof. Arithmetic on refined values yields the base type
(DOC-SPEC 12), so `let c = a + b` with `a, b: Int{0..=10}` has `c` in `0..=20`, not the
refinement. No new trust is added. test/0068 pins (b) with `let c = a + b; c * k`.

**Collection.** Inference pushes each candidate node into `arith_sites` (as it does `div_sites`);
`settle_refine_sites` also builds the prover when `arith_sites` is non-empty and calls
`prover.fits(&arith_sites) -> HashSet<u32>`, stored as `Facts.fits` (syntax node ids, per file,
like `Facts.proved`).

**IR.** One enum, `pub enum Overflow { None, Checked, Proved }`, on `Expr::Binary { op, lhs, rhs,
loc, op_at: Loc, overflow }`, `Expr::Unary { op, expr, loc, overflow }` and `Expr::Std { ..,
overflow }`. `None`: the operation cannot trap `Overflow` (comparisons, `%`, `!`, any operand
that is not a built-in integer: `Float`, `Duration`, …). `Checked`: an integer operation that keeps
its check. `Proved`: the checker proved its result lies in its type's root range. Lowering sets it
from the operand type (`facts.ops` / the std member) and `facts.fits`; hand-built nodes (laws,
mono `Builtin::Arith`, the `a.add(b)` method forms) use `Checked` for an integer operand, `None`
otherwise. On `Expr::Std`, `Checked` marks a std integer member that can trap `Overflow` (`abs`,
`pow`, `gcd`, `lcm`; `abs` may be `Proved`), from one list in lowering. `op_at` is the operator
token's position where lowering has the syntax node (`binary()`, and mono's resolution of `x + x`
on a type parameter, which has it), else `loc`. `loc` stays the expression start: what an
`Overflow` trap reports, so no expected trap output moves; in `a + b + c` both `+` share it.

**Interpreter.** `eval.rs` `binary`/`unary`/`Std`: only `Proved` skips `fit_int`, building
`Value::Int` from the `i128` result (division by zero is still its own trap); a `None` from
`checked_*` still goes to `fit_int`, never unwraps. A `debug_assert!` checks the value is in
range, so every conformance run in debug is a soundness check of the proofs. A counter
`overflow_checked` (like `requires_checked`) counts checks run, for a Rust test.

**Query.** `agl query overflow <fn>` (clap: `Query { kind: QueryKind }`, `QueryKind::Overflow {
func }`). Lowers the package (`lower_package`); diagnostics with errors → print them as `agl check`
does, exit 1. `<fn>` is matched against each `Func.name` with its instance's type arguments
(`<Int>`, mono.rs) removed: equal, or ending with `.` + `<fn>`. No match → `agl: no function
`<fn>`` on stderr, exit 2 (usage); this includes a generic function with no instance, which has
no lowered body (said in the message). Matches from more than one declaration (different
`Func.loc`) → `agl: `<fn>` is ambiguous: a, b` on stderr, exit 2. Instances of one generic
declaration are united and deduplicated by (`op_at`, operator).

Walks the body, the `requires`/`ensures` expressions in `Func.contract` (they run at every call
unless proved), and each closure the body creates (`Expr::Closure(id)` into `Program::lambdas`,
recursively). One line per `Checked` operation, sorted by (file, line, col):

```
src/main.agl:4:12 +
src/main.agl:7:5 neg
src/main.agl:9:14 abs
```

`<path>:<line>:<col>` is `op_at` for `+ - * /` (the call's start for a method form), the `-` for
negation, the call's `loc` for a std member; the operator is `+ - * /`, `neg`, or the std
member's name. A function with none prints nothing and exits 0.

## Errors and recovery

No new diagnostic. A file with errors does not run, so the query prints the diagnostics and stops.

## Spec gaps

- **QY-1** query output format (spec gives none): the line above; a method form `a.add(b)` prints
  as its operator at the call's start. Pinned by query/0001, query/0006.
- **QY-2** naming `<fn>`: qualified name or a dot-boundary suffix, type arguments ignored;
  unknown (an uninstantiated generic included) or ambiguous is a usage error (exit 2). Pinned by
  query/1001, query/1003, query/1004, query/0005.
- **QY-3** what counts as an "integer operation" (DOC-SPEC 4's list): `+ - * /` and negation on a
  built-in integer type (refinements included), the `Add`/`Sub`/`Mul` method forms on one, a
  generic operator instantiated at one, and the std integer members that can trap `Overflow`:
  `abs`, `pow`, `gcd`, `lcm` (every `num.rs` native that calls `fit_int` or traps `Overflow`).
  Not: `%` (cannot overflow), `Float`, `Duration` and `Instant` arithmetic and the `std.time`
  constructors (not integer types, though they can trap `Overflow`), the `Seq` count-from cursor
  (its increment is inside std, not in the function). A member used as a value
  (`let f = math.lcm`) is listed where it is named (`Expr::StdFunc` carries its position and
  `overflow`), never proved. Pinned by query/0001, query/0006, query/0008, query/0009.
- **QY-4** a site is proved only against its type's root range, never a refinement's: `a + a`
  with `a: Int8 in 0..=10` is proved though `0..=20` leaves the refinement. Pinned by query/0001
  (`p`), test/0068.
- **QY-5** a query case exits 2 for a usage error; the `1NNN` name of decision C-4 covers any
  non-zero status for this kind, and `status` holds which. Pinned by query/1001.
- **QY-6** `agl --json query overflow <fn>` prints one JSON object per kept operation a line,
  in QY-1's order, `{"col":…,"line":…,"op":…,"path":…}` (keys sorted, as agl's other JSON
  output). Pinned by query/0010.

## Conformance plan

New kind `conformance/query/` (`crates/agl/tests/query_suite.rs`): a package, `args` (the query
arguments, one a line), `expected.txt` (stdout only), `status`. `0NNN` exits 0, `1NNN` non-zero.

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| query/0001-overflow-kept-and-elided | accepts | QY-1, QY-3, QY-4: `Int8` params kept, refined sums elided, `a + a + x` lists only the outer `+`, `neg` of `Int8` kept and of a refinement elided, `abs` of `Int` kept and of a refinement elided, `pow` listed |
| query/0002-overflow-division | accepts | `MIN / -1`: divisor `1..=10` elided, `-10..=-1` kept, dividend excluding MIN elided; `%` never listed |
| query/0003-overflow-none | accepts | a function with no kept check prints nothing |
| query/0004-overflow-closure | accepts | a closure's operation is listed |
| query/0005-overflow-generic-instances | accepts | QY-2: `twice<T: Add>` at `Int` and `Int8` lists its `+` once |
| query/0006-overflow-forms | accepts | `requires` clause op listed; `-128` at `Int8` elided; unsigned `u - v` kept; `UInt64` `w * w` kept; `a.add(a)` listed; `Float` ops and `%` not |
| query/1001-overflow-unknown-fn | rejects (2) | QY-2, QY-5 |
| query/1002-overflow-check-error | rejects (1) | a package with a type error prints diagnostics |
| query/0007-overflow-ensures | accepts | an `ensures` clause's op listed |
| query/0008-overflow-std-members | accepts | QY-3: `math.gcd`, `math.lcm`, `Int` `pow`, `Int8` `abs` listed; `UInt8` `abs` proved; `let f = math.lcm` listed where named |
| query/0009-overflow-statement-forms | accepts | QY-3: a kept `+` inside `while`, `for` over a range and a list, `while let`, `guard let`, `assert`, `defer`, `match`, `if`, `?`, a constructor, a tuple, a list, an `f` literal, `select` |
| query/0010-overflow-json | accepts | QY-6: `--json` prints one object per kept operation |
| query/1003-overflow-ambiguous | rejects (2) | QY-2: `Cart.grow` and `Bag.grow` |
| query/1004-overflow-uninstantiated-generic | rejects (2) | QY-2: a generic with no caller has no instance |
| test/0068-overflow-elided-runs | accepts | elided `+ - * / neg abs` compute the right value at their range edges |
| test/1056-overflow-kept-traps | rejects | kept `+ * / neg abs` trap at run time (`x + x` at 100, `x * 2` at 100, `-128 / -1`, `-(-128)`, `abs(-128)`, unsigned `0 - 1`); `let c = a + b; c * k` keeps its check (QY-4's soundness) |

Rust test `crates/agl-check/tests/overflow_elision.rs`: `overflow_checked` is lower with elision
for a program of proved ops, and equal for unproved ones.

## Review

- spec-reviewer (design, aa74c62a): fix-then-ship — 5 MAJOR (generic instance names, contract
  walk, non-integer ops listed, QY-3 list unrecorded, rejecting cases) and 1 MINOR (method forms)
  fixed in this note.
- spec-reviewer (review, 2d546939): fix-then-ship — no unsound elision; 3 MAJOR (std member as a
  value missed, gcd/lcm unpinned, `--json`) fixed in de6ba164; 3 MINOR: 2 fixed, MAX_NEST case
  rejected (sound by construction).
- rust-reviewer (review, 2d546939): fix-then-ship — 3 MAJOR (test gaps) fixed in de6ba164; 3
  MINOR: natives comment fixed, `narrow` cost and duplicated operand map deferred (#489).
