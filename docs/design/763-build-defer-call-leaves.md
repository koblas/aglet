# 763: agl build compiles a deferred call that leaves its block

**Implements:** DOC-SPEC 10 "Defer" as ST-14 and RS-17 read it; BK-35 (same output as `agl run`).
**Builds on:** design 712, "`defer`" and "Pads". **Status:** built

## Scope

`agl build` compiles a deferred call whose argument leaves through `return`, `break` or
`continue` (ST-14), instead of refusing it under BK-4. `0043` leaves `build-skip`. A failing `?`
inside a deferred call already builds (712, `0041`); this slice only pins it next to a leaving
call. Nothing else changes: no run-time defer list, no new runtime function.

## Design

All in `crates/agl-llvm/src/emit.rs`, `Fn`.

**ST-14 as an emission rule.** The interpreter runs each block's calls in that block
(`agl-interp` `block_deferring`): a call whose flow is `Return`, `Break` or `Continue` returns out
of its block at once, so the rest of that block's calls are skipped and each enclosing block, on
the way out, runs its own calls for the new flow. The emitter matches that by changing what a
nested exit sees while block `j`'s calls are emitted:

- `defers` is cut to blocks `0..j`: block `j`'s own list and those of the blocks inside it (whose
  calls this walk already emitted) are set aside and put back after block `j`'s calls, also when
  emission fails. Each entry records how many loops were open when its block opened:
  `defers: Vec<(usize, Vec<Expr>)>`.
- `loops` is not cut (`ret_value`, `break`'s release of inner `for` lists and the pad key all read
  every open loop). Only `break n` / `continue n` resolve differently: a stack `skips` of ranges
  `base_j..open` (loops open at block `j`'s opening, loops open when the walk started) marks loops
  the argument cannot see, and `n` counts visible loops from the top. So `break n` in the argument
  names the loop lexically around the `defer`, not around the exit that started the walk. Today's
  `in_defer` refusal guards exactly that mismatch; the skip ranges replace it.
- A block or loop opened inside the argument is pushed on top as usual, visible, so a `break`
  aimed at a loop inside the argument, and the argument's own `defer`s, behave as now.

`deferred_with(v, from)` becomes a loop over blocks `j` from innermost down to `from`; each step
cuts `defers`, pushes a skip range, emits block `j`'s calls newest first, and restores both. A
nested `return` then calls `deferred_with(v2, 0)` on the cut stack, so it emits the argument's
blocks and blocks `j-1..0`, never block `j` or deeper; a nested `break`/`continue` to an enclosing
loop `L` emits blocks `L.defers..j`.

**Why this is not re-entrant.** Each nested walk sees strictly fewer of the frame's blocks than
the walk it sits in (block `j` and deeper are cut), so nesting ends after at most one level per
block, and no call is emitted twice on one path. The nested exit ends its path (`ret` or `br`,
then `dead()`); the outer walk's remaining code is on the other branch of the argument's `if`,
and is emitted as today. Each leaving call adds a copy of the outer blocks' calls, the same cost
as a `return` written there; nested leaving calls compound, so `k` nested blocks that each defer
one cost about `2^k` copies. That is inline emission's price (DOC-SPEC 15 `defer` row), and
ordinary code nests a handful at most. The build refuses nesting past eight walks (BK-4,
`MAX_DEFER_NESTING`), so the cost is bounded (`2^8` copies).

**What the nested exit releases.** Scopes and holds are not cut: the walk's held value `v` (the
outer exit's result, or a block's tail) sits in the innermost scope, so the nested `return`
(`release_scopes(0)`) and a nested `break`/`continue` (`release_scopes(L.depth)`, `L` encloses
`j`) release it, as a failing deferred `?` already does. The loops between `L` and the exit that started the walk are still being left; since `loops` is
not cut, `break`'s release of every loop after `L` and `ret_value`'s release of all of them cover
their `for` lists as today. A `break` to a loop opened in the argument releases only loops above
it.

**Pads and abandon actions.** Unchanged. A pad releases the frame's scopes and held temporaries
and abandons live unfinished resources by liveness, never by reading `defers` (712 "Pads"), and
`loops` is not cut, so the change does not touch it: a trap in a leaving call's argument unwinds through the call's pad,
which releases what is live, the held `v` included (`1131`). A resource whose deferred finishing call a
leaving call would skip is rejected by the checker (`check/1232-defer-misuse`). A resource inside
the held `v` is not: the replaced exit never gives `v` away, and the checker accepts that today
(#771, unsound accept, out of this slice). The nested exit then releases `v`, which abandons the
resource inside it, as `agl run` drops it, so build and run agree (`0160`). A `?` that fails inside a nested walk is the failure exit it is today.

## Errors and recovery

No diagnostic is added. The refusal `a deferred call that leaves its block` goes away; the
`a \`break\` outside a loop` refusal stays for an index the cut stack cannot resolve (the checker
rules that out).

## Spec gaps

DOC-SPEC 10 "Defer" (rev 841) says only that the call runs when its block exits normally; it is
silent on a call that itself leaves. ST-14 and RS-17 fill that and settle the order. One build row, **BK-57**: a deferred call that leaves
is compiled as ST-14 reads it; the nested exit runs the calls of the blocks outside the one whose
walk it ends, and its `break n`/`continue n` count loops from the `defer`'s position. BK-29's
last sentence (the refusal) is superseded, recorded in the new row since rows are add-only.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `agl-run/0043-build-defer-call-leaves` | accepts | the issue's `return` in an argument; off `build-skip` |
| `agl-run/0157-build-defer-break-continue` | accepts | deferred `break` and `continue`; a walk started by `break 1` from an inner loop, where the deferred `continue` counts from the `defer` (lexical); a `for` list released; a `break` to a loop inside the argument; the argument's own `defer` |
| `agl-run/0158-build-defer-leaves-nested` | accepts | a leaving call during a walk started by `return` with a counted value (`String`), released; an outer block's leaving call inside the nested walk |
| `agl-run/0157` (more) | accepts | `labelled`: a `continue outer` counted past the loop the walk started in (`n` = 1 past a skip range); `continue_started`: a walk started by `continue`, replaced by a deferred `break` |
| `agl-run/0158` (more) | accepts | `argument_block`: the argument's block has its own `defer` and leaves; its call runs first |
| `agl-run/0160-build-defer-leaves-abandons-resource` | accepts | a leaving call replaces `return Some(s)`; `s` is abandoned on build as on run (#771) |
| `agl-run/0161-build-defer-leaves-nested-too-deep` | accepts on run; build refuses (`build-skip`, `build-stderr`) | nine nested blocks whose deferred calls leave: the ninth walk is refused at the deferred call that would start it (BK-4, BK-57) |
| `parse/1191-defer-break-counts-from-defer` | rejects `syntax-enclosing-loop-missing` | a deferred `break` with no loop around the `defer`, run by a `return` inside a `for` |
| `agl-run/1131-build-trap-in-leaving-deferred-call` | rejects (trap) | trap in a leaving call's argument, inside a `for` over a list whose loop the walk skips: the pad releases what is live, the held value and the list included; no further deferred call runs |
| `agl-run/0159-build-defer-leaves-then-try-fails` | accepts (`main` reports the `Err`, status 0, as `0041`) | inner leaving `return` with a counted payload, then an outer deferred `?` fails: the payload is released, the error is the result |

Every case runs under `agl run` and `agl build` with the same output and no leak (BK-35).

Also updated: `0043`'s header comment, `docs/toolchain/build.md` (the refusal row and the sample
`agl build` refusal), and 712's last `defer` sentence is left as the record of that slice.

## Seen, not filed

- The parser rejects any `?` in a deferred call's argument, also one in a `defer` nested in the
  argument's block, which runs at that block's exit: `defer pass({ defer say(io, "x")?; 1 })`.

## Review

- spec-reviewer (design, 319ec4be): fix-then-ship — 3 MAJOR (resource in the held value, `n` ≥ 1 past a skip range, rejecting case) and 3 MINOR fixed in the note and cases; checker gap filed as #771
- spec-reviewer (review, d0884702): ship — 2 MINOR (unpinned `break`/`continue` replaced by `return`, block tail released) fixed in ae0deecf
- rust-reviewer (review, d0884702): fix-then-ship — 1 MAJOR (code doubles per nested leaving call) fixed in de87818a with `MAX_DEFER_NESTING` and `0161`; 1 MINOR (`while`/range loops) fixed in ae0deecf; 1 MINOR (internal `break` guard) left as is
