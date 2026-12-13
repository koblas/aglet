# 716: Drop the checks the interval rules prove, in compiled code

**Implements:** DOC-SPEC 4 ("Where the interval rules in section 12 prove that a result fits, the
check is not emitted"), DOC-SPEC 12 interval rules, DOC-SPEC 15 Int row ("The check is dropped
where the interval proves the result fits"; shifts "through a compare and `select`"), DOC-SPEC 15
line "The checker already computes intervals. Pass them to code generation". **Pitfalls:** IMP-13
(intervals must be sound; never guess narrower). **Status:** built

## Scope

What already works, found by building a probe with `agl build` and reading its IR (no change):

- `+ - * /` and prefix `-` that `Prover::fits` proves are lowered `Overflow::Proved`
  (`lower/body.rs` `fn overflow`), and `emit.rs` drops their intrinsic and trap. A loop counter
  below a known bound is already proved: `for i in 0..<n { let a = i + 1 }` and
  `while i < n { i = i + 1 }` emit a plain `add`. The `for` counter's own step is an unchecked
  `add` after an `icmp eq` against the end. Sums into a `var` stay checked, as the rules require
  (a `var` has its type's range; "The checker tracks no relation between two names").

What this slice adds, each a check `emit.rs` writes today though the checker proves it away:

1. **`abs`.** The `"abs"` arm emits its compare against the minimum and `overflow_if` whatever
   `Expr::Std.overflow` says. Gate both on `overflow != Overflow::Proved`, as `Expr::Unary` neg
   already does.
2. **Shift count.** `shift_left` / `shift_right` always emit `icmp uge count, w` and one or two
   `select`s, even for a literal count. Where the count's interval is untainted and lies in
   `0..=w-1`, `w` the width of the **receiver** type, emit the bare `shl` / `ashr` / `lshr`.
3. **`/` and `%` guards.** Each integer division emits a zero test branching to `agl_rt_stop`,
   and, for signed types, `icmp eq b, -1` with either the `MIN / -1` overflow test or the `srem`
   `select`. Where the divisor's interval is untainted and excludes 0, drop the zero test. Where
   it excludes -1, drop the `-1` compare, the `MIN` compare, the `and` and the `select`. A
   `Div` already `Proved` stops emitting its dead `neg1`, `min` and `and` lines too.

Out of scope:

- **Bounds checks.** No index bounds check is emitted yet: indexing is not in the build (#713).
- **The preemption strip check** for a range whose bounds' intervals prove at most 4096 passes
  (DOC-SPEC 15 Loop row). Today only a literal-to-literal range drops it. Deferred: #741.
- `pow`, `gcd`, `lcm` stay checked (the IR comment says only `abs` may be `Proved`).
- Interface-method operators (`lower/mono.rs:490`) and value-form operators
  (`lower/body.rs:1204`) stay `Checked` with no facts, as today. Generic instances are lowered by
  `body.rs` with their unit's facts (`lower/mod.rs:172-223`), so they get `fits` today and get
  `known` too: sound, since an `Int`-typed node's interval does not depend on `T` and a `T`-typed
  node has no range at check time. Pinned by a run case.

## Design

Facts come only from `Prover` (`agl-check/src/types/infer/interval.rs`), read the way `fits`
reads them: `self.ivt(n)` gives `(Option<Iv>, taint)`; a fact holds only when the interval is
`Some` and taint is `false`. No second analysis.

- **Checker.** A new `Prover::known(&mut self, nodes: &[u32]) -> HashMap<u32, (i128, i128)>`
  returns the untainted interval of each node that has one. `Facts` gains
  `known: HashMap<u32, (i128, i128)>`, filled at infer.rs beside `fits` for: the right operand of
  every `/` and `%` in `div_sites` (`%` is not in `arith_sites`), kept only where the operand's
  root type is an integer as `Prover::divisors` checks; and the count argument of every call to
  an integer `shift_left` / `shift_right` (collected like `abs_callees`).
- **IR** (`agl-ir/src/lib.rs`). A new `pub struct Known { pub lo: i128, pub hi: i128 }`:
  "the interval the rules of DOC-SPEC 12 prove for an operand; code generation drops a check
  only on it". `Expr::Binary` gains `divisor: Option<Box<Known>>` (boxed to keep `Expr` small) (`Some` only for `Div` / `Rem`
  with a fact). `Expr::Std` gains `count: Option<Box<Known>>` (`Some` only for a shift with a fact).
  Separate fields, not `overflow`, so `agl query overflow` output does not change.
  Every other constructor passes `None` (`own.rs`, `laws.rs`, `mono.rs`, `closure.rs`,
  `task.rs`, tests).
- **Lowering** (`lower/body.rs`). Where it builds a `Div`/`Rem` `Binary` or a shift `Std`, it
  looks up the operand's AST node in `facts.known`.
- **Emit** (`agl-llvm/src/emit.rs`). `binary_on` takes the divisor fact; the shift arm reads
  `count`; the `abs` arm reads `overflow`. The test for each drop is on the interval alone:
  zero dropped iff `lo > 0 || hi < 0`; `-1` dropped iff `lo > -1 || hi < -1` (or unsigned);
  shift guard dropped iff `lo >= 0 && hi < w`.
- **Interpreter.** Unchanged: where a fact holds, the dropped guard could not have fired, so the
  value is the same.

Soundness argument. The interval `ivt` gives a node is the one the rules give at that point:
narrowing from `if`, `while`, `match`, `&&`, `||` holds only until it ends (an assignment, a `mut`
pass, a loop back-edge, a `defer` reading at block exit: design 612; a closure captures a copy),
and the same facts already decide every `Proved` `+`. An operand whose interval leaves its type
has trapped before the division or shift runs (IV-21); a refined value was checked where it
entered its refinement (DOC-SPEC 15 Refined-integer row). Taint (IV-19b) always comes with an
error at the bad bound, so under `agl build` the `!taint` filter is a guard, not the argument.

## Errors and recovery

No diagnostic is added or changed. A missing fact is `None`, which keeps every check: the
failure mode of a bug in the plumbing is a slower program, never a dropped check, as long as
`Some` is built only from `Prover::known`.

## Spec gaps

- DOC-SPEC 4 names overflow checks; the shift guard and the divisor guards are not overflow
  checks but the same "interval proves it" reading applies (DOC-SPEC 15 line: "Pass them to code
  generation to drop overflow and bounds checks"). Recorded as BK-39.
- A divisor proved nonzero only by the "not zero" fact of a `!= 0` guard (DOC-SPEC 12 `a / b`
  row, NZ-1) and not by its interval keeps its zero test, which can never fire. Sound, and keeps
  the IR fact a plain interval. Recorded in BK-39; pinned by an IR test.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `agl-run/0085-build-proved-checks-dropped` | accepts | proved `abs`, shift by a proved count on `Int` and `Int8`, `%` and `/` by a proved divisor give `agl run`'s output |
| `agl-run/0086-build-near-miss-checks-kept` | accepts | count 0 to 64 at 64 gives 0, signed `shift_right` past the width gives -1, `MIN % d` with `d` in -1 to 5 at -1 gives 0 |
| `agl-run/0087-build-narrowing-ends-keeps-guards` | accepts | `if k < 8 { k = k + 64; x.shift_left(k) }` gives 0; a divisor whose `!= -1` narrowing ends at an assignment, then `MIN % d` at -1, gives 0 |
| `agl-run/0088-build-generic-proved-divisor` | accepts | `x % 8` inside a generic function instantiated at two types |
| `agl-run/1073-build-abs-near-miss-traps` | rejects | `abs` on `Int8` whose interval reaches -128 traps `Overflow` |
| `agl-run/1074-build-min-div-near-miss-traps` | rejects | `Int8.min_value / d`, `d` in -1 to 5 under `d != 0`, at -1 traps `Overflow` |
| `agl-run/0089-build-proved-divisor-at-minus-one` | accepts | a proved `100 / d` runs a bare `sdiv` with `d` at -1 and prints `agl run`'s -100 |
| `agl-run/1075-build-minus-one-divisor-traps` | rejects | `d` exactly -1: no zero test, the `MIN / -1` test kept, traps `Overflow` |

IR-shape unit tests in `agl-llvm/src/emit.rs`, counting inside one function's `define … }`:

| Dropped | Kept (near miss) |
| --- | --- |
| `i + 1` under `for i in 0..<n`, `i = i + 1` under `while i < n` (no `with.overflow`) | `s = s + i` into a `var` |
| `abs(x)` with `x: Int8` in -127 to 127 | `x` in -128 to 127 |
| `x.shift_left(k % 8)` on `Int8`, `k: Natural` | `k % 9` on `Int8` |
| `x.shift_right(k % 64)` on `Int` | `k % 65`; a count from a `var` changed in a loop (tainted) |
| `x % 8`, `x / 7`, a divisor in -7 to -3 (no `agl_rt_stop`, no `icmp eq … -1`) | `x % d` with `d` in -1 to 5, nonzero by guard: keeps `-1` select |
| `x / d` with `d` in 1 to 9 | `x / d` under `if d != 0`, `d: Int`: zero test kept (BK-39) |
| `x / d`, `d` in -1 to -1: zero test dropped | its `-1` / `MIN` overflow test kept |
| `u.shift_left(k % 8)` on `UInt8`; `u % 8` on `UInt64` (no zero test) | `k % 9` on `UInt8` |

Benchmark: a hot loop in the scratchpad using `%` by a literal, a shift and `abs`, plus
`agl-run/0058`'s `busy`, built from `main` and from this branch (both `clang -O0`), timed over
several runs. Reported in the PR.

## Seen, not filed

- The zero test's `agl_rt_stop` message still says "not built yet … (#103)", though the checker
  now proves every built divisor nonzero: `fn f(x: Int, d: Int) -> Int { if d != 0 { x / d } else { 0 } }`.

## Review

- spec-reviewer (design, 13e21a4a): fix-then-ship — 4 MAJOR fixed in this revision, 3 MINOR fixed (strip check to #741)
- spec-reviewer (review, 64096a44): ship — 3 MINOR fixed in db029640 (cases 0089, 1075; loop near-miss IR test)
- rust-reviewer (review, 64096a44): fix-then-ship — 1 MAJOR (untested `excludes` paths) and 3 MINOR fixed in db029640, 8e90cad8
