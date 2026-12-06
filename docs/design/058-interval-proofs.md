# 058: Interval proofs: E0700 and E0710

**Implements:** DOC-SPEC 12 (interval rules, refinements), 4 (rule 1 of subtyping, overflow),
9 (a divisor that may be zero does not compile). **Pitfalls:** IMP-13 (sound; full range when no
rule applies), IMP-14 (no shadowing). **Issues:** #241 (E0700), #103 (IN-7, E0710).
**Status:** built

## Scope

E0700 rejects every value accepted at a refined type without a proof, and E0710 every integer `/`
or `%` whose divisor's interval holds zero. Once both stand, a conforming program never holds an
out-of-range refined value, so the run-time stand-in of design 052 (decision RC-1, ruling #240)
goes: `Expr::Refined`, `Facts::refine_in`, `Facts::place_refine` and the write-back checks.

Left open, each with a comment on its issue:
- **#124 (SR-G), a refinement of a refinement.** Whether the declaration is legal is a ruling. The
  engine already reads such a type as the intersection of its levels (`refined_range`), so E0700
  works either way. A `ruling` issue asks; nothing here changes the declaration.
- **#147 (TL-11), a constant in a bound.** A question about which bounds are legal and about E0260.
  Here a level whose bound is not a literal has no known range, so nothing proves a value into it
  (IV-9).
- **Joins (#253), literals in type arguments (#244) and type paths through a refinement (#263,
  `Pct.truncate(500)`, `Pct.max_value` typed `Pct`)** belong to design 059. A value that 059 still
  records as a refinement site is an E0700 site here; until #263 closes, such a type path is a value
  of the refinement that nothing proved.
- **Std constructor fields (#149, RC-9).** `http.Response(status: 700, …)` records no site, so an
  out-of-range `Status` can exist and the intervals that trust `Status` are wrong for it. The
  natives keep their own range checks; the gap is recorded (IV-13).
- **Overflow-check elision (DOC-SPEC 4) and `agl query overflow`.** The interval of every integer
  operation is now known, but the interpreter keeps its checks (unobservable), and the query command
  is not built. Both, with E0701, wait for #286.

## Design

**Sites.** E0700 judges exactly the entries `settle_refine_sites` keeps today (design 052): the
success arm of an expected-type check whose expected type is a refinement the value's own type does
not already lie in, after E0197 for another module's opaque type has had its turn. Two changes:
- An operator operand held to the other operand's type (`s == n`, the `read` flag) is read at the
  base type (DOC-SPEC 3, 12). It is no site: no E0700, and no check.
- A `mut` argument, or a `mut self` receiver, whose place is refined and whose parameter type does
  not lie in that refinement is a site (IV-7), as is one through a function value. `xs.push(4)`
  on `xs: Short` (`List<Int> len 0..=2`) is one. This replaces the RC-5 write-back check.
- A generic call that instantiates a type parameter bounded by `Add`, `Sub` or `Mul` at a
  refinement is a site at the call (IV-14). DOC-SPEC 12 says arithmetic on refined values yields
  the base, but the interfaces return `Self`, so `sub<Neg>(-1, b: -1)` would compute a `Neg` that
  nothing proved. Ruling #277 asks; the interim E0700 names the fix `sub<Int>(…)` or a
  conversion `Int(x)` of the arguments.

**Judging a site** (`types/infer/interval.rs`, `impl Walk`, run from `settle_refine_sites`). The
judge descends through the nodes that pass a value on: parentheses, a block's tail, each branch of
an `if`, each arm of a `match`. A branch typed `Never` is skipped. At each leaf:
- its own type already lies in the refinement: proved;
- every level is an integer range: proved when the leaf's interval lies in the intersection of the
  levels (`refined_range`, moved from `exhaust.rs` to the new module and taught std refinements);
- a `Float` range: proved for a float literal, possibly negated and parenthesised, inside the range;
- a `len` range: proved for a string literal (counted in scalars, no placeholders) or a list
  literal, whose length lies in the range;
- a `matching` level: nothing is proved until a pattern matcher is built (IV-8, #278).

Each leaf that fails gets one E0700, deduplicated by node, since a block and its tail, and an `if`
and its branches, are all sites (design 052). A leaf already covered by E0201, E0197 or an E0200
gets none.

**Intervals.** `interval(n) -> Option<Iv>`, with `Iv { lo: i128, hi: i128 }`, `None` for a
non-integer expression. Every result is intersected with the range of its type, since a value
outside it has trapped with `Overflow` (DOC-SPEC 4). Bounds therefore stay within 64 bits, and a
product fits in `i128`. Memoised per node. A left-nested operator chain (`a + b + c + …`) is
evaluated along its spine without recursion, so its length is unbounded. Any other nesting deeper
than 256 gets its type's range (IV-12): sound, and no stack overflow (#255).

| Expression | Interval |
| --- | --- |
| Integer literal | `n..=n` |
| Immutable local (`let`, a parameter without `mut`, a pattern binding) | `let x = e` or `let x: T = e` with a name pattern: `interval(e)` within `T`'s range. Otherwise its type's range. Then narrowed |
| A module constant (`let` at module level) | Declared in the same file: its initializer's interval. In another file: its initializer when that is an integer literal, else its type's range (IV-3) |
| `var`, `mut` parameter, field, call, anything else | The range of its settled type (IMP-13) |
| `( e )`, block, `if`, `match` | The inner value; the hull of the branches that are not `Never` |
| `-a`, `a + b`, `a - b`, `a * b` | Interval arithmetic |
| `a / b` | Truncating division at the corners of `a` and of `b` with zero removed (its negative and positive parts, hulled). `b` must exclude zero (E0710); when `b` is `0..=0` the result is `a`'s interval, so E0710 is the one report |
| `a % b` | With `m` the larger of `|b.lo|` and `|b.hi|` (zero removed as for `/`): `0..=m-1` when `a` is non-negative, `-(m-1)..=0` when it is non-positive, else `-(m-1)..=m-1` (IV-6) |
| `a.min(b)`, `a.max(b)`, `a.abs()` | The matching bounds (prelude methods of every integer type) |
| `a.clamp(low: l, high: h)` | `max(l, min(a, h))`, as the native computes it, so `low > high` stays sound: `max(l.lo, min(a.lo, h.lo))..=max(l.hi, min(a.hi, h.hi))` |
| A lossless conversion `T(x)` | `interval(x)` (IV-5) |

**Narrowing.** A use of an immutable integer local walks up its ancestors and applies:
- the condition of each enclosing `if`, true in the then-block and false in the else-branch;
- for each earlier statement in an enclosing block that is an `if` whose then-block has type
  `Never`, its condition, false;
- the arm of each enclosing `match` whose scrutinee is that local (IV-4).

A condition gives facts through `( )`, `!` (swap), `&&` (both, when true), `||` (both negated, when
false), and a comparison. The right operand of `&&` is narrowed by the left being true, and that of
`||` by the left being false, since it runs only then (IV-15). A comparison `<`, `<=`, `>`, `>=`, `==`, `!=` with the local on either side and any
integer expression on the other, whose interval is computed where the comparison stands. `!=`
(or `==` when false) removes a point only at an end of the interval, so `d != 0` proves `d: Natural`
positive but not `d: Int`. No relation between two names is tracked: the other side contributes its
interval only.

**E0710.** Each `/` and `%` whose operands are an integer type (recorded in `facts.ops`, which
gains the two operators) is checked after the file: the divisor's interval must exclude zero. A
float division is untouched.

**Removed.** `Facts::refine_in`, `Facts::place_refine`, `mut_arg_places`, the lowering hooks,
`ir::Expr::Refined` and its eval arm, and the RC-1 text. The natives keep their own range checks
for a value that reaches them untyped (SR-17, RC-9), with the text no longer naming E0700 as
unbuilt. The interpreter's "E0710 not built" stop stays as an internal guard.

## Errors and recovery

- **E0700** at the leaf: `` `Pct` takes 0..=100, but this value is only known to lie in
  0..=150 `` (or `` is any `Int` ``, or, for the literal-only forms, `` only a literal is proved to
  fit `Ratio` ``). Two `review` fixes: `Pct.of(x)`, which returns an `Option<Pct>`, and the clamp
  into the range: `x.clamp(low: 0, high: 100)`, or `x.max(1)` / `x.min(h)` for a range open at one
  end. A `mut` argument or receiver, a generic call (IV-14) and a level with no known range get no
  fix; the last says its bound is not a literal.
- **E0710** at the divisor: `` the divisor may be zero: it is only known to lie in 0..=100 ``. No
  fix; the message names `Positive` and a guard that narrows, `if d > 0`.
- No cascades: one per failing leaf, none under another error at the same node, and the value
  still has its refined type afterwards.

## Spec gaps

| Id | Gap | Reading |
| --- | --- | --- |
| IV-1 | Which values are "accepted at a refined type" | The kept expected-type sites of design 052, minus operator operands, plus `mut` write-back (IV-7) |
| IV-2 | Where E0700 goes when a block, `if` or `match` and its tail are all sites | Once, at each failing leaf |
| IV-3 | A module constant's interval | DOC-SPEC 12's `let` row: its initializer's interval when the constant is in the same file; from another file only a literal initializer is read (the checker types one file at a time), else its type's range |
| IV-4 | `match` narrowing beyond the arm's own pattern | A literal or range arm narrows to its pattern. A later wildcard or binding arm gets the scrutinee's interval with earlier arms trimmed off its ends only. A bare binding pattern gets that interval too |
| IV-5 | A lossless conversion | Keeps its operand's interval, which the conversion cannot change |
| IV-6 | `%` when the divisor is not `1..=m` | `m = max(|lo|, |hi|)` over the divisor without zero; the result's sign follows the dividend's, as the interpreter's `%` does |
| IV-7 | A refined place passed as `mut` to a wider parameter (RC-5) | E0700 at the argument or receiver: the callee may write back any value of its parameter type |
| IV-8 | A literal at a `matching` refinement | DOC-SPEC 12 proves it, but no matcher is built: E0700, saying so, at every `matching` site (#278). Sound, and loosened once the matcher exists |
| IV-9 | A level whose bound is not a literal (#147), or a form with no check | No range is known, so nothing is proved: E0700. This holds for `Int`, `Float` and `len` bounds, and for `in` over a type DOC-SPEC 12 does not list (`String in "a"..="m"`). `in ..` bounds nothing and proves everything |
| IV-10 | What a `len` literal is | A string literal without placeholders, counted in scalars of its decoded value (escapes and `"""` text decoded), or a list literal |
| IV-11 | A `for` binder | Its type's range: DOC-SPEC 12 gives it no rule |
| IV-12 | Nesting deeper than 256 (not an operator chain); a long narrowing walk | Its type's range. Narrowing looks at no more than 1024 ancestors and earlier statements for one read; a fact beyond that only widens the interval. A 300-term chain and a 300-link `let` chain are still proved |
| IV-13 | Std constructor fields (#149, RC-9) | Unchecked until #149; the natives' own checks remain |
| IV-14 | A type parameter at a refinement, bounded by an interface that can hand back or write back `Self` | **Ruling #277.** E0700 at the call until ruled, for `Add`, `Sub`, `Mul`, every std interface, and each package interface with a member that names `Self` or takes anything `mut`. `Data`, `Json`, `Show` and `Ord` are exempt |
| IV-15 | The right operand of `&&` and `||` | Narrowed by the left, which DOC-SPEC 12 does not say but is sound |
| IV-16 | `-0.0` at a `Float` range starting at `0.0` | In range, as `R.of` has it (`-0.0 == 0.0`, DOC-SPEC 4) |
| IV-17 | `!=`, or `==` when false, on a local | It removes the point only at an end of the interval; inside, the interval stays whole |
| IV-18 | `T.min_value` and `T.max_value` | Their type's range, as any field read: sound, but they are known points (#285) |

Decisions IN-7, IN-13, RC-1, RC-4, RC-5 and SR-17 (its "fails at the argument" half) are marked
superseded by these. RC-2 maps to IV-8 (`matching`), IV-9 (bounds) and #124 (refined bases).

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0150-interval-proofs` | accepts | Each interval row and narrowing rule proving a value into `Pct`, `Natural`, `Positive`, `Byte`: literal, `let` (plain and annotated), same-file constant, `+ - * / %` and `-`, `min`/`max`/`abs`/`clamp`, `Int(b)`; `if` true and else branch, `!`, `&&`, `||`, a `Never` guard, `match` literal, range and trimmed wildcard, the `&&` right operand; `Float` literals including `-0.0`, `len` string and list literals; a refined refinement; a `mut` argument at the same refinement; operands read at the base; a 300-term chain; E0710 clean with `Positive`, a literal, `if d > 0` and `d != 0` on `Natural`; float division |
| `check/1370-refinement-not-proved` | rejects E0700 | Each site (tail, `return`, argument, method, function value, lambda, `let`, assignment, record and variant field, `Some`/`Ok`, generic result, arm, constant, `mut` argument directly and through a function value, `mut self` receiver `xs.push`); each rule's failing form (`p + 1`, `%` with a signed dividend, `min`/`max`/`abs`/`clamp` too wide, `Int(b)` with `b: Int8` at `Byte`, `!` swapped, the else branch, an `if` whose block is not `Never`, a wildcard after a middle range arm, `||` true branch, a `var`, a relation between names, a call, another file's computed constant); an out-of-range literal; `Float`, `len` and `matching` sites; a non-literal bound; a generic `Sub` or `Twice` at a refinement (IV-14); a `len`, `Float` or `String` range with no check (IV-9); a field, `-`, `*`, unary `-`, `/`, `%` (IV-6), a half `&&` guard (IV-15), a `for` binder (IV-11), `"""` text past the length; one E0700 for a block, `if` and tail; an E0700 then a clean `10 / p` |
| `check/1371-divisor-may-be-zero` | rejects E0710 | `Int` and `Natural` divisors for `/` and `%`, a negative-only `%` divisor clean beside them, `d != 0` on `Int`, a `0..=0` divisor with no E0700 after it |
| `test/0041-refinement-checks` | accepts | Proved forms run unchanged |
| `test/1023-refinement-unproved` | removed | Its sites move to `check/1370` |
| `check/0017`, `test/1005`, `1010`, `1019`–`1022`, others the blast radius finds | accept / reject | Unproved values rewritten to proved forms, `R.of` or `clamp`; native failures keep their span |

## Review

- spec-reviewer (design, note draft): fix-then-ship. The BLOCKER (generic `Sub` at a refinement) became IV-14 and ruling #277. The MAJORs were fixed in the note: std fields recorded (IV-13), `clamp` with `low > high`, `matching` made sound (IV-8, #278), division over a divisor without zero, same-file constants (IV-3), the chain depth (IV-12), and the missing cases. Of the MINORs, the E0710 guard text, `&&`/`||` right operands (IV-15), the one-sided clamp fixes, the superseded list, the overflow scope note, decoded `len` and `-0.0` (IV-16) were taken. `Pct.truncate` and `Pct.max_value` belong to #263 (design 059).
- spec-reviewer (review, 1fb44db): fix-then-ship. The BLOCKER (any bound that hands back `Self`, not only `Add`, `Sub` and `Mul`) was fixed by widening IV-14, and #277 was told. MAJORs fixed: `len`/`Float` bounds that are not literals, and `String in`, now give E0700 (IV-9); the missing cases (field, `var`, `-`, `*`, unary `-`, `/`, IV-6, IV-15, IV-11, `"""`, another file's literal constant) were added. MINORs: the E0199 cascade was fixed, IV-17 was recorded; `T.min_value` went to #285 (IV-18), and E0701 and check elision went to #286.
- rust-reviewer (review, 1fb44db): fix-then-ship. MAJORs fixed: narrowing no longer allocates and stops after 1024 steps (IV-12), `arm_interval` is memoised, and cases were added for std refinements, another file's literal constant, a 300-link `let` chain, and `Iv` unit tests. MINORs: the prover is skipped when there is nothing to prove, and `MAX_NEST` stands alone; level blame, the `covered` scan and the range helper went to #284.
- spec-reviewer (review round 2, c9f177d): ship. The widened IV-14, IV-9 and the added cases hold; no new false acceptance.
