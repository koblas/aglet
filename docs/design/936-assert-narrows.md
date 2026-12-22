# 936: an `assert` narrows the rest of its block

**Implements:** DOC-SPEC 12, "An `assert` narrows like a guard" (rev 858; D-82, U-72). **Pitfalls:** IMP-13. **Status:** built

## Scope

After `assert c, "…"`, the later statements of the same block are narrowed as the true branch of
`if c` would be. Every condition that narrows a true branch counts: comparisons, `&&`, `!`, and
the "not zero" fact of design 662. The check stays at run time in `agl run` and `agl build`, and
the `traps` line still says `Assertion`.

Out of scope: a fix that offers an `assert` (the spec names none), facts from `requires` or
`ensures` clauses, a relation between two names (DOC-SPEC 12 tracks none).

## Design

One change, in `Prover` (`crates/agl-check/src/types/infer/interval.rs`):

- `Guards.conds` holds, for each statement of a block that teaches something to the statements
  after it, its position, its condition, the truth the condition has there, and the words a
  diagnostic cites it by. `block_guards` fills it from two sources: a `never_guard` statement
  (condition false, "the guard", as today) and an `AssertStmt` (its first child, condition true,
  "the assertion").
- The `Block` arm of `narrow_facts` passes that truth and those words on, for live and dead facts.

`never_guard` itself does not change: `apart` (VN-9) uses it to ignore changes inside a block that
never reaches the read, and an `assert` has no such block.

Everything else is reused:

- `cond` reads the condition, so what narrows is by construction what narrows an `if`.
- `live(cond)` ends a `var`'s fact at a change after the condition starts (612). The loop stop, the
  `defer` stop (VN-8) and the closure rule (VN-3) apply unchanged, because the walk is the same.
- The arm takes only statements *before* the one the read is in. So a read inside the condition or
  the message gets nothing from its own `assert` (the message runs only when `c` is false), and an `assert` in an inner block teaches nothing outside it.

Sound because a false assertion ends the task: the statements after it run only when `c` held.

**The run-time check.** `Stmt::Assert` has no "proved" flag, and `emit.rs` and the interpreter
always evaluate and branch, so nothing can drop it. No interval of a read inside the condition
depends on the condition itself. The later facts reach the backend through `Prover::fits`,
`known` and `requires`, so an overflow, shift, divisor or `requires` check they prove is dropped,
after the assertion in program order. `api/graph.rs` finds `assert` by syntax, so `Assertion`
stays on the `traps` line, and `Contract` goes when every `requires` called is now proved.

## Errors and recovery

No new code. Fewer `contract-refinement-not-proved` and `contract-divisor-zero`. A call after an
`assert` that makes its `requires` certainly false is now `contract-requires-violated`, as it is
inside the `if`. The "because" lines cite "the assertion on line N", and what ended its fact.

## Spec gaps

- **AN-1.** Which statements an `assert` narrows: the later ones of its own block, at any depth
  inside them. Not its own condition or its message, and not what follows an enclosing block (DOC-SPEC: "the
  rest of the block").
- **AN-2.** `||` narrows nothing, as in the true branch of an `if`. `mut` parameters stay
  un-narrowed (VN-5).
- **AN-3.** The "because" list names the source "the assertion". DOC-SPEC 12 says only "a guard".

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0163-assert-narrows` | accepts | the issue's example; `&&`; `!`; literal on the left; `==`; `!= 0` and `> 0` for a divisor; two asserts that add up; a `var`; a `var` changed after the read in a loop; reads in a nested block, a loop that does not change the name, a closure, a `defer` on a parameter; an `assert` in a block that is a `let`'s value; a `requires` made true |
| `check/1547-assert-narrowing-ends` | rejects | AN-1: read before, in its own condition, in its message, after the inner block or `if` that holds the `assert`. After an assignment, after a `mut` call, in a loop that changes the `var`, in a `defer` on a `var` (VN-8). AN-2: `\|\|`, `mut` parameter. Wrong polarity (`assert n < 0`), a condition on another name, a shadowing `let`, `!= 0` for a refinement (NZ-2), and for a divisor once an assignment ended it (NZ-1). `assert n <= 0` then `requires n > 0` is `contract-requires-violated`. AN-3 in the "because" lines: live, ended, and beside a guard of the same block |
| `api/0039-traps-assert-narrows` | accepts | `traps Assertion` alone when the `assert` proves the callee's `requires`; `Contract` with it when it does not |
| `agl-run/0193-build-assert-proves-checks` | accepts | same output from `agl run` and `agl build` for a shift, a divisor and an addition proved by an `assert`, and for a shift whose fact an assignment ended |
| `agl-run/1132-build-assert-kept` | rejects | a false `assert` that proves the check after it traps `Assertion` in both |

IR-shape unit test in `agl-llvm/src/emit.rs`: after `assert k < 8`, `5.shift_left(k)` has no
`icmp uge`, and the assertion's compare and trap call are there; with `k` a `var` assigned between
the two, the shift guard stays.

Docs: `docs/language/contracts.md` (the interval rules), `docs/language/keywords.md` (`assert`),
`agl guide`, and the explain texts of `contract-refinement-not-proved`, `contract-divisor-zero`
and `contract-requires-violated`.

## Seen, not filed

- A condition that is itself an error leaves the later read refused too, as in an `if` today:
  `assert n >= missing, "x"` then `takes(n)` gives `contract-refinement-not-proved` beside the name error.
- A change of a `var` inside the message ends the fact, though the message never runs on the path
  that goes on: `assert s >= 0, f"{dec(mut s)}"`. Sound, only wider than it could be.

## Review

- spec-reviewer (design, 4a59b832): fix-then-ship — 2 MAJOR (the message, an ended "not zero" fact) and 2 MINOR (mixed sources in one block, the other explain texts and the guide) folded into the note and cases
- spec-reviewer (review, 5b494d3b): ship
- rust-reviewer (review, 5b494d3b): ship
