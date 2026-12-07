# 348: scaled cycle-search limits, dense lambda frames, nested `find_cause` failures

**Implements:** DOC-SPEC 6 ("Checked at the definition", rev 507), DOC-SPEC 5 (closures), DOC-SPEC 9 (`find_cause`). **Issues:** #348 (DI-3d), #378 (IN-G2), #395 (DI-F4). **Ruling:** #399 (opened here, ruled at rev 507). **Status:** built

## Scope

1. **#348.** E0251's symbolic search (DI-3b, design 068) stops at a fixed term depth of 16 and 4,096 states per start node, so a bound-call ring of 20 impls (today in `check/0282-bound-call-no-cycle`) passes `check`. The limits now scale with the set searched. A cycle the scaled search still cannot reach is the residue ruled on in #399.
2. **#378.** A lambda's frame is as large as its enclosing body's (CL-1). Each lambda gets its own dense slot numbering.
3. **#395.** A `find_cause` traversal built while another one it refers to is still being built is cached as succeeding even when that one later fails; a call into it traps at `src/main.agl:0:0`.

Out of scope: a complete decision procedure for bound-call cycles (#399); anything under `types/infer/`.

## Design

**Scaled limits (`types/inst_cycle.rs`).**
- `search` gets its limits from the strongly connected set of the **extended** graph that holds its start node (also when `judged` starts it from a smaller plain set): `depth = max(16, 1 + Σ over that set's give edges of the full depth of the edge's type)`, clamped to `MAX_TERM_DEPTH = 60` (under `put`'s own 64), and one work budget per set (see Review: the fix pass replaced the per-search state limit). The floors keep every cycle the search finds today found (it only searches further). `TERM_DEPTH`/`STATES` go.
- What it guarantees: a bound-call move binds an impl's parameters to subterms, so it never deepens a term; a give edge deepens it by at most its type's full depth. So a growing cycle whose path visits each (node, method) at most once before returning stays within the depth limit, and is found **if the search reaches it before the state limit** (the search is breadth-first over every state within the depth, which can be exponentially many). A longer cycle, one past the depth clamp, or one the state limit cuts off passes `check` (DI-3d, #399).
- **What a cut search does** (ruling #399, DOC-SPEC 6 rev 507: "The checker never reports E0251 for a set of functions it could not finish judging"). `symbolic` reports nothing on `Truncated`, and neither does `judged` (a plain-graph set holding an impl's parameter): its old fallback, E0251 at the set's first growing use when the search is cut, goes. `check/0048-deep-judged-no-cycle` (within the limits) and `check/0054-cut-judgement-no-cycle` (past the clamp) are accepted.
- The builder times `agl check` on the largest `check/` cases and `examples/` before and after; the numbers go in the Review section, and a case over 0.5 s halves `MAX_STATES`.

**Dense lambda frames (`lower/body.rs`; `agl-ir` `Lambda`; one function in `agl-interp` `eval.rs`).**
- Each lambda has its own slot numbering: each `Open` gets its own `next` and its own binding-id → slot map. A lambda's parameters and own bindings take its slots in the order met. A read of a binding not in the innermost frame's map allocates a slot for it in each enclosing lambda frame that lacks it, outward to the frame that binds it, so a capture read only by an inner lambda is a capture of each lambda between.
- `ir::Lambda::captures` becomes `Vec<(Slot, Slot)>`: (slot in the enclosing frame, slot in the lambda's frame). `takes` stays enclosing-frame slots, a subset of the captures' first parts. `Lambda::slots` is the lambda's own count; `finish_lambdas` no longer sets the enclosing body's size. `refine_value`'s synthetic lambda has one slot.
- `agl-interp` `make_closure` stores each capture and each taken value at its inner slot; `closure_frame` is unchanged. No other interp edit (shared touch-list note for DF-38).
- Per-frame state that must move: `binding()` and the union-dispatch temporaries insert into the innermost frame only; `self_slot` is a binding of the method's frame (captured like any other); `ensures`'s `result` slot and each `old(e)` slot belong to the function's frame and are read through the capture path (today they skip `read_slot`, so a lambda in an `ensures` clause would read its own frame); `err_arm` is reset per lambda as today. The `mut`-parameter read-back (CL-3) uses the lambda's own parameter slots.

**Nested `find_cause` failure (`lower/mono.rs`).**
- Tarjan-style: `Mono` keeps a stack of the traversals being built, and each finished traversal that depended on one still being built stays **provisional**, tagged with the stack index of the oldest traversal it depends on, until that one finishes. A cache hit on a key on the stack, or on a provisional key, lowers the current frame's low-link to that index. When the traversal at an index finishes: if it failed, it and every provisional key tagged with an index at or above it are cached `Err(why)`; if it succeeded, those keys become final (or are re-tagged to the next lower low-link). The error returns up to the outermost `find_cause` site, which traps there (design 274). No failed body is reached through a cached `Ok`; the `Loc::default()` comment goes.

## Errors and recovery

- E0251 as today: one per distinct first growing use, at that use. The ring reports once.
- No new diagnostics. The `find_cause` failure stays a run-time `OutOfMemory` trap at the caller's `find_cause` site.

## Spec gaps

- **DI-3d** (new row, ruled #399, DOC-SPEC 6 rev 507): a cycle that closes only through a call dispatched to an impl is E0251 when the search finds it within its limits; past them (the depth clamp, the state limit, a cycle that must go round a sub-cycle) the program checks and a call that reaches it traps `OutOfMemory` (#374). A cut search reports nothing. DI-3 and DI-3c get a trailing "superseded by DI-3d / design 348" note.
- **CL-1** gets a trailing note: a lambda's frame is its own, numbered densely; a capture maps an enclosing slot to one of its slots (design 348).

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0282-bound-call-no-cycle` | accepts (edited) | the S0–S19 ring and its comment move out; the rest unchanged |
| `check/1206-bound-call-ring` | rejects | the 20-impl `Show` ring: E0251 once, at its first growing use (#348) |
| `check/0048-deep-judged-no-cycle` | accepts | `b` at `Twin<T>` calls `a` at `Twin<T>` 18 deep, `a` calls nothing: E0251 today, none after (#348) |
| `check/0054-cut-judgement-no-cycle` | accepts | the same `Twin` shape 64 deep, past the clamp: the cut judgement reports nothing (#399) |
| `check/0055-branching-ring-state-limit` | accepts | a 64-impl ring each calling two next types: the shared budget runs out, nothing reported, fast |
| `check/1218-direct-ring-with-impl-call` | rejects | a direct generic ring past the clamp whose plain set holds an impl's parameter: E0251 once (a cut judgement still reports a cycle that does not close only through dispatch) |
| `check/1219-judged-cycle-past-old-depth` | rejects | a judged set whose cycle nests 18 deep per round: found within the scaled limits, E0251 once |
| `check/1220-inherent-ring-past-clamp` | rejects | a ring through an inherent method past the clamp: E0251 once (an inherent call is not dispatch) |
| `check/0049-bound-call-ring-past-search` | accepts | a 64-impl ring, past the depth clamp: the residue of DI-3d passes `check` (#399) |
| `test/1040-bound-call-ring-past-search` | rejects | the same ring run: traps `OutOfMemory` at the call (#374) |
| `test/0059-lambda-frames` | accepts | many bindings around a small lambda, captures two and three levels out (only the innermost reads the outer binding), a capture taken after the binding changes, closures made in a loop, a `mut` lambda parameter, a `spawn` taking a resource, `R.of` as a value, `self` in a method's lambda, a union-method call inside a lambda, a lambda in an `ensures` clause reading `old(n)` (`result` inside a lambda is mistyped by `types/infer`, deferred #413) |
| `test/1012-find-cause-nested-past-instance-limit` | rejects | mutually recursive error unions searched with the package cap reached mid-search: the call traps `OutOfMemory` at the `find_cause` site, not `0:0` (#395) |
| `test/1013-find-cause-provisional-past-instance-limit` | rejects | E1's traversal builds E2 (refers back to E1), then E4 (refers to E2 only), then passes the package cap: a later `find_cause` on E4 traps at its own site, not `0:0` (#395) |
| `test/0060-find-cause-recursive-success` | accepts | `find_cause` through two- and three-type recursive rings answers `Some`/`None`: the provisional-to-final and re-tag paths (#395) |
| agl-check unit `lambda_frame_is_dense` | — | a body of 1,000 `let`s with a lambda capturing one: `prog.lambdas[0].slots` = captures + params + own bindings (#378) |

## Review

- spec-reviewer (design, draft): fix-then-ship — 7 MAJOR (depth formula vs whole-term cut, `judged` reports on a cut, completeness claim, cases pinning nothing, `ensures`/`old` in a lambda, captures-first impossible in one pass, provisional keys off the stack) and 1 MINOR (DI-3c) folded into the note
- Built in 8910d046. Departures: `judged` silent on a cut (ruling #399, after the design review); 1012 and 1013 use recursive sum types (`Wrap(inner: …)`, as 1038 does), since a `|` union cannot refer to itself. `test/1040` traps at the recursive `far(S0(self))` in the S63 impl, the call that passes the copy limit. Timings (release): all 437 `check/` cases 6.23 s before, 6.11 s after; 50 `examples/` 0.227 s, 0.207 s; `check/0049` 0.017 s, 0.05 s, so `MAX_STATES` stays
- spec-reviewer (review, d5820b2d): fix-then-ship — 1 BLOCKER (a cut judgement silenced a direct ring holding an impl's parameter), 2 MAJOR (`result` in a lambda unreached, #413 deferred; no `find_cause` success case), 2 MINOR (DI-3d row placement, judged/state-limit coverage) fixed in 13c760b3 and the records
- rust-reviewer (review, d5820b2d): fix-then-ship — 1 BLOCKER (state blow-up, 57 s / 1.96 GB on a branching ring), 1 MAJOR (no state-limit case), 2 MINOR (repeated searches, `local` fallback) fixed in 13c760b3; 1 MINOR (`Mono::finish` quadratic, bounded by the package cap) left
- Fix pass 13c760b3: one work budget per widened set, counted in term parts (`64 × |set| × depth²`, 65,536 to 2^20) replaces the per-search state limit, since a term that doubles each step ran past 180 s under a state count; searches memoised per (start, method); `check/0055` 0.25 s, all 441 `check/` cases 6.48 s
- spec-reviewer (review round 2, 2fa065b1): fix-then-ship — 1 BLOCKER (`direct` dropped inherent-impl parameters, losing a ring with no interface) fixed in 49068a82: `direct` splits every impl parameter by method; `check/1220-inherent-ring-past-clamp`
- rust-reviewer (review round 2, 13c760b3): ship — 2 MINOR: `direct` rebuilds the whole graph per cut set (left, needs thousands of cut sets); a shared budget could starve a later start, fixed in 49068a82 by a per-search floor (4,096 states no deeper than 16, then the shared budget); `check/0055` 0.80 s release
