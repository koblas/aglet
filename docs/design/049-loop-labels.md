# 049: Loop labels and the bare `for` loop

**Implements:** DOC-SPEC (rev 451) 2 (`Label`, `[ Label ] "for" Block`, `"break" [ lower ]`,
`"continue" [ lower ]` in `Stmt` and `Jump`), 7 ("A loop with no condition", "Loop labels" and
the paragraph after it), 11 (a jump in a select arm names its loop), 14 (E0044; E0061–E0063).
**Decisions:** D-42, U-37. **Issue:** #225; ruling #231. **Status:** built

## Scope

| In | Out |
| --- | --- |
| Parsing labels, `for { }`, `break name`, `continue name` | Nothing deferred so far |
| E0062, E0063 (parser pass on the finished tree), E0044 (`loop { }`, `while (true)`, `for (;;)`) | |
| `while true { }` is E0010; `agl fmt` prints `for { }` | |
| Checker (scope, types, linearity) and lowering resolve a jump to its loop; the interpreter runs labelled jumps | |
| Rewriting every case and example that writes `while true` or a bare jump inside a match or select | |

## Design

**Tree.** A new kind `LoopStmt` for `for Block`. A label is two tokens, `lower` and `:`, at the
start of the loop node (`ForStmt`, `LoopStmt`, `WhileStmt`, `WhileLetStmt`); a jump's name is a
`lower` token after `break`/`continue` in `BreakStmt`/`ContinueStmt`. Tokens rather than a
`Label` node keep the node-child positions the checker reads (`kids.first()` is a `while`'s
condition) unchanged.

**Parser.** `stmt` takes a label when the statement starts `lower ":"` and the next token on
the same line is `for` or `while`. `for` followed by `{` is a `LoopStmt`. `jump` takes a
`lower` on the same line after `break`/`continue`. The E0061 counter is unchanged.

**Shared resolver** (`agl_syntax::loops`, public): `label_of(loop)`, `jump_name(jump)`, and
`jump_target(tree, tokens, src, jump) -> Option<Target { node, outer }>`: walk up from the jump,
stopping at a `Lambda` or `FnDecl`; a loop is a candidate only when the jump sits in its body
block (a header jump belongs to the loop outside, CL-7). A bare jump takes the first candidate; a
named one the first whose label matches. `outer` counts the candidates skipped. The parser pass,
the checker and lowering all use it, so they agree.

**Label pass** (`parser/labels.rs`, after `defer_not_call`, skipped when the parse has errors so
nothing cascades). For each jump with a target:
- **needs a name** when `outer > 0`, or a `MatchExpr`/`SelectExpr` lies between it and the target
  loop's body;
- bare and needs a name → **E0062** at the keyword. Safe fix: insert ` name` after the keyword
  and, when the loop has no label, `name: ` before the loop. Every E0062 of one unlabelled loop
  carries the same whole fix (the loop label and every jump of that loop that needs it), so the
  fixes never apply half: `apply_fixes` skips the duplicates.
- named but not needed → **E0063** at the name, safe fix removes it — unless no jump to that loop
  needs the label at all, in which case one E0063 sits on the loop's label and its fix removes
  the label and every name that points to it.

A named jump with no target is E0063 ("labels no enclosing loop"); the safe fix removes the name
only where the bare jump would be legal, and there is no fix otherwise (LB-4). A loop label equal to an
enclosing loop's label is E0063 with no fix. A loop label that no jump *needs* is E0063 at the
label, fix removes it. A repeated label suppresses the other E0063s for it and for the loop it
repeats (LB-3), and a label named only from a lambda inside the loop gets nothing (LB-10).

**Fix name** (spec silent): the loop's own label if it has one; else `run`, then `run2`, … the
first not used by an enclosing or nested loop. Not `loop`: `loop: for {` would read as the
foreign idiom E0044 rejects. A bare jump always acts on the innermost loop, so the loop an E0062
fix labels is the jump's innermost one.

**E0044** on the error path (`idioms.rs`): `loop` followed by `{` at statement start; `for ( ; ;`,
checked before the C-style `for (` rule that today gives E0023.
On the success path: a `WhileStmt` whose condition is a `ParenExpr` around `true` (any depth);
safe fix rewrites the header to `for`.

**Formatter.** `unit_results` gains `loops`: a `WhileStmt` whose condition is the literal
`true` (no parens; parens are E0044). The builder prints its `while` as `for` and drops the
literal, only when no comment sits between `while` and `{` (the guard `-> ()` uses); the self-check reads that node as `LoopStmt` with a `for` token and no condition.
E0010 then comes from `check_file` as for every other canonical rewrite.

**Codes.** E0044 (`foreign-loop`), E0062 (`label-needed`), E0063 (`label-not-needed`) join
`codes.rs` with `agl explain` text; none provisional (DOC-SPEC 14 names them).

**Positions.** A label puts two tokens before the loop keyword. Code that takes a loop node's
first token or span start as the keyword (fmt `stmt_start`, spans anchored at the loop) is
audited.

**Checker.** `for { }` is not `Never`, as `while true` is not (FL-2). `LoopStmt` joins the loop kinds in scope, infer and linearity; linearity's loop
stack records each loop's node, and a jump joins its state into its target's entry, not the
innermost one. **IR**: `Expr::Break(u32)`, `Expr::Continue(u32)` carry `outer`; `for { }` lowers
to `Stmt::While` with a `true` condition. Lowering maps loops one to one (every loop kind becomes one
`Stmt` loop), so `outer` counts IR loops. **Interpreter**: `Flow::Break(n)`/`Continue(n)`; a
loop body that sees `n > 0` passes on `n - 1`; every match on `Flow::Break`/`Continue`
(`eval.rs`, `sched.rs`) is updated.

**Finding the sites to rewrite.** Grepping misses multi-line arms. Once the pass is built, run
`agl check` and the fmt check over every conformance case, example and inline AGL source in the
Rust tests, and rewrite what E0062 and E0010 flag; plus `grep -rn 'while true'` over `crates`,
`docs`, `README.md`.

## Errors and recovery

The label pass runs only on an error-free parse. A jump already E0061 has no target and gets
nothing more. A `name:` not followed by `for`/`while` takes today's path (E0050 at the `:`).

## Spec gaps

LB-1 to LB-12 in `docs/decisions.md` ("Loop labels"); LB-3, LB-4 and LB-9 are ruling #231.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `parse/0050-loop-labels` | accepts | labels on all four loops, `for { }`, named jumps, tree shape |
| `parse/1093-label-needed` | rejects | E0062 in a match arm, a select arm, a scrutinee and a guard; the whole fix per loop |
| `parse/1094-label-not-needed` | rejects | E0063 unused label, unneeded name, unknown name, repeated label |
| `parse/1095-foreign-loops` | rejects | E0044 `loop { }`, `while (true)`, `for (;;)`, each also labelled |
| `parse/1096-label-jump-in-lambda` | rejects | E0061 alone for a named jump in a lambda |
| `parse/1097-label-own-line` | rejects | LB-6 |
| `check/1237-bare-for-not-never` | rejects | LB-7: E0112 |
| `fmt/0029-bare-for` | accepts | `for {}` and labels stay |
| `fmt/1054-while-true` | rejects | E0010, rewritten to `for {}` |
| `check/0101-loop-labels-linear` | accepts | a resource moved or kept across `break outer` / `continue outer` |
| `check/1236-loop-labels-linear` | rejects | a resource left held on a `break outer` or `continue outer` path (E0500) |
| `test/0036-loop-labels` | accepts | labelled break and continue run across match, select, nested loops; a `defer` runs on a labelled break |

## Review

- spec-reviewer (design, 564d01e): fix-then-ship — 7 MAJOR fixed before code (needs vs names, invented names that clash across nested fixes, one cause for a repeat, header jumps LB-9, lambdas LB-10, pinning cases for LB-5..8, missing accepting/rejecting cases), MINORs fixed (`name: loop`, header `continue` at run time) or taken to ruling #231 (LB-4)
- spec-reviewer (review, e2ab57e): fix-then-ship — 4 MAJOR fixed: `for {}` left only by `break` in the linearity pass (LB-7), `loop {` as a value (LB-12), a misspelt name's fix made review (LB-14, added to ruling #231), a lambda's labels a fresh scope (LB-10); MINORs fixed (spec examples re-extracted at rev 451, `run: if` pinned, E0044 in docs/language/omissions.md)
- rust-reviewer (review, e2ab57e): fix-then-ship — 1 MAJOR fixed (label pass was O(loops × jumps); jumps now bucketed per loop, 80,000 labelled loops check in 0.5 s, was 14 s); MINORs fixed (dead guards in `while_true`, the `while` keyword index, resolver unit tests) or deferred (#234, one label helper)
- spec-reviewer (round 2, f48dd56): fix-then-ship — 1 MAJOR fixed: a misspelt label gave two E0063s; a loop holding a jump whose name labels nothing now gets none at its label, and that jump's E0063 has no fix (LB-14)
- rust-reviewer (round 2, f48dd56): ship
