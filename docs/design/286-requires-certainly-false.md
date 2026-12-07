# 286: E0701, a `requires` certainly false at a call

**Implements:** DOC-SPEC 12 (Contracts: "At each call, the checker evaluates `requires` under the
interval rules. Certainly false is error E0701"; Interval rules). **Pitfalls:** IMP-13 (sound;
full range when no rule applies). **Issues:** #286. **Status:** built

## Scope

E0701: a call whose argument intervals make one of the callee's `requires` clauses false for
every value they allow. It reuses design 058's interval engine (`Prover`) for the arguments.

#286 names three more uses of the same engine; this slice leaves them, each with an issue:
- **Removing a run-time `requires` check that a call proves true**: #436. The judge below already
  answers "certainly true"; carrying it into the IR and the interpreter, and a case that observes
  it, is that issue's work.
- **E0701 for std functions with a `requires`** (`rng.int(low:, high:)`): #440.
- **Overflow-check elision and `agl query overflow`**: #437. DOC-SPEC 15 puts `agl query` at step 8,
  and the query is the one way to observe the elision.

## Design

**What "certainly false" means.** No values the arguments can hold make the clause true: for every
one it is false or traps. The judge is sound for that: it may answer `Unknown` where the clause is
certainly false, never `False` where some allowed value makes it true (IMP-13).

**Clause summary** (`types/infer/interval.rs`, new `Clause` enum and `fn summary`). A callee's
`requires` clauses are read from the callee's own syntax (`env.units[u].ast`, so a callee in
another file or module works the same way) into a small tree over the parameters:

```rust
enum Term { Lit(i128), Point(i128), Param(usize), Neg(..), Bin(Punct, ..), Abs(..), Min(..), Max(..), Clamp(..) }
enum Clause { Bool(bool), Cmp(Punct, Term, Term), Not(..), And(..), Or(..), Unknown }
```

Accepted shapes: integer literals (negated too), parameter names (`self` included), parentheses,
unary `-`, `+ - * / %`, the rows of DOC-SPEC 12's interval table that need no local facts
(`x.abs()`, `x.min(y)`, `x.max(y)`, `x.clamp(low: a, high: b)`, and `T.min_value` /
`T.max_value` as points, IV-18), the six comparisons, `&&`, `||`, `!`, `true`, `false`. Every
integer term of one comparison must have the same root integer type: the parameters' declared types
give it, and a literal must lie in that type's range (else it has its E0201). Anything else (a
call, a field, a constant, a parameter of a non-integer or generic type, operands of two integer
types, a literal out of range, a name that does not resolve) is `Unknown` for a `Bool` position
and makes the enclosing comparison `Unknown`. So the comparison that carries its own error (E0199,
E0200, E0201, E0710) never makes the clause false, and neither does a part the judge does not
read; another conjunct that is false still does (`Unknown && False`). Each clause is
summarised once per callee (memo keyed by the callee's unit and `FnDecl` node). A callee with no
`requires` costs nothing.

**Judging** (`fn judge_requires`, three-valued `Truth { True, False, Unknown }`). For each
parameter the call's argument node gives `Prover::iv(arg)`, so the caller's narrowing applies
(`if n > 0 { f(n) }`); a parameter with no argument node, or a non-integer one, has no interval
and every comparison that reads it is `Unknown`. An empty argument interval (dead code under
contradictory guards) makes the whole clause `Unknown`, as an empty interval is proved for E0700
(RQ-5). Terms use 058's `Iv` arithmetic; when both operands are points, `/` and `%` compute the
exact point. Each term's result is met with its **root** integer range (`Walk::root_range`, as
IV-21 does), not with a refinement's: arithmetic on refined values computes at the base (DOC-SPEC
12, IV-14), so `p + 1` of `p: Pct` is `1..=101`. An empty meet (the operation overflows at every
allowed value) and a `/` or `%` whose divisor holds zero make the comparison `Unknown` (RQ-3). A
comparison is `False` when no pair of values from its two intervals satisfies it (`a < b` with
`a.lo >= b.hi`; `a == b` with disjoint intervals; `a != b` with both the same point), `True` when
every pair does, else `Unknown`. `!`, `&&`, `||` combine by Kleene logic: `Unknown || False` is
`Unknown`, `Unknown && False` is `False` (the clause is then false or traps at every value).

**Sites.** Recorded during inference where a call to a declared function or method is resolved
(the places that fill `Walk::callees` for a `FnDecl`), as `(call node, callee unit, FnDecl node,
argument node per parameter)`; judged in `settle_refine_sites` after `sites` and `divisors`, with
the same `Prover` (the "file with nothing to prove" test gains this list). Every call in the file
counts, wherever it sits: a function body, a `requires`/`ensures` clause, a test file. A generic
callee counts; a parameter of a type-parameter type has no interval. Not sites:
- a call through a function value or a lambda: its type carries no clause (RQ-1);
- an interface method: an impl function's `requires` is E0230 (IM-10);
- a std function: its signature carries no clause today (RQ-1, #440);
- a call whose callee is not resolved, or with an argument typed `Unknown`;
- a call with an argument that already has an E0700, E0710, E0201 or E0200 at or inside it (one
  diagnostic per root cause; the `covered` test of 058 extended to the argument's span).

## Errors and recovery

- **E0701** `requires-certainly-false`, registered beside E0700 with its explain text. One per
  call, at the call expression's span, for the first clause in declaration order that is `False`:
  ``this call makes `requires n > 0` of `f` false: `n` is -5..=-1 here``, naming each parameter
  the clause reads with its argument interval. Help names the fixes: guard the call, or pass a
  value the clause allows.
- No cascade: the call keeps its type, nothing else is reported for it, and a later clause of the
  same call is not reported (one root cause per call).
- Never panics: summary depth is capped like 058's nesting cap (IV-12); past it the clause is
  `Unknown`.

## Spec gaps

Rows in `docs/decisions.md` (ids RQ-1 to RQ-5); IN-6 is amended to say E0701 is built and the
elision is #436:
- **RQ-1, which calls are judged.** Calls with a static callee declared in the package, wherever
  they sit. A function value carries no clause in its type, so its call is checked at run time
  only. Std functions with a `requires` wait for #440.
- **RQ-2, clause shapes.** The integer and logical shapes above, which are every row of DOC-SPEC
  12's interval table that needs no local fact; any other part is unknown (IMP-13). A clause may
  be false at every run and still compile; never the reverse.
- **RQ-3, a clause whose arithmetic overflows at every allowed argument value, or divides by a
  divisor that may be zero.** That comparison is unknown, not false, even though such a clause can
  never hold: the run-time `Overflow` trap is the report the programmer sees for it today, and the
  choice keeps the judge to what DOC-SPEC 12 calls true or false.
- **RQ-4, one E0701 per call.** The first false clause; the others share the root cause, the
  arguments.
- **RQ-5, an empty argument interval.** Unknown: the call is unreachable under its guards, and
  E0700 likewise proves anything there.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0085-requires-proved-or-unknown` | accepts | Clauses true or unknown at the arguments: a narrowed argument, a refined argument, a shape the judge does not read (`xs.len() > 0`), a function value with a false literal, overflowing clause arithmetic (RQ-3), the root-range meet (`p + 1 > 100` with `p: Pct`), dead code under contradictory guards (RQ-5), an argument with its own E0700 is the one report (in 1268), a clause with an out-of-range literal (its E0201, in 1268), `Unknown \|\| False`, a generic callee with a true clause, a call in a test file and in an `ensures` clause, `==` and `!=` that may hold, a callee in another module |
| `check/1268-requires-certainly-false` | rejects | E0701 for a literal, a negated literal, a negative refined argument, a narrowed else branch, `%` of two points, `&&`/`\|\|`/`!` clauses, `abs`/`min`/`max`/`clamp` and `Int.max_value` terms, `==` of disjoint intervals and `!=` of one point, a labelled argument, a `self` receiver, a generic callee, a call inside an `ensures` clause, a test-file call, a callee in another module, and only the first of two false clauses (RQ-4); one E0700 and no E0701 for an argument that fails its refinement; one E0201 and no E0701 for a clause literal out of range; one E0710 and no E0701 for a clause divisor that may be zero |

## Review

- spec-reviewer (design, 148b5b7a): fix-then-ship — 7 MAJOR fixed in the note (root-range meet,
  empty interval RQ-5, arguments and clauses with their own errors, the interval table's method
  rows, std callees deferred to #440, cases), 2 MINOR fixed (criterion restated, IN-6 amended)
- spec-reviewer (review, 8427c2b5): fix-then-ship — 1 MAJOR (a refinement's own `abs`/`min`
  read as std) fixed in 7e53b1f3, 3 MINOR fixed in 7e53b1f3
- rust-reviewer (review, 8427c2b5): fix-then-ship — same MAJOR and 1 coverage MAJOR fixed in
  7e53b1f3, 3 MINOR fixed in 7e53b1f3
