# 612: A guard narrows a `var` until it changes

**Implements:** DOC-SPEC 12, interval rules (rev 569, D-53 under U-48): the `var` row of the
interval table and the three `var` bullets under "A comparison between a name and an expression
with a known interval narrows the name". **Pitfalls:** IMP-13 (never guess narrower).
**Status:** built

## Scope

- A `var` local is narrowed by the same guards as an immutable one (`if`, `&&`/`||`/`!`, an
  early-exit `if` whose block is `Never`, `match` literal and range arms), but a fact holds at a
  read only while nothing can have changed the `var` since the guard ran.
- `contract-refinement-not-proved` (E0700) offers a third fix, declaring the type, when the
  refused value is a `var` of type `Int` whose initializer fits.
- `var i: Natural = 0; i = i + 1` is already accepted on `main` (the result of `+` is intersected
  with `Int`'s range, so `i + 1` lies in `1..`); this slice pins it with a case, no code.
- `crates/agl/src/guide.md`: the refinement paragraph (about line 574) and the range-loop counter
  lines (about 1463) say a guard narrows a `var` until it changes, and show `var i: Natural = 0`.
- Out: `mut` parameters stay un-narrowed (the spec names `var` only; see VN-5). `while`
  conditions gave no facts here; ruling #689 (design 689, WN-1) later made them a source. Relations between two
  names stay untracked.

## Design

All in `crates/agl-check/src/types/infer/interval.rs`.

1. `Prover::binding` keeps `immutable = false` for `VarStmt`, but `Prover::name` now calls
   `narrow` for a `VarStmt` local too (not for a `mut` parameter). The base is still the declared
   type's range.
2. **Change index, per `var`, built once per function and memoized in the prover.** A change of
   local `id` is one of:
   - an `AssignStmt` whose target's place root is `id`; its *point* is the end of the statement
     (the right side is read before the write, so `if s >= 0 { s = need(s) }` keeps the fact in
     `need(s)`);
   - a call argument marked `mut` or `take` whose place root is `id`, or a receiver passed to a
     `mut self` or `take self` method (`mut_receivers` / `take_receivers`); its point is the start
     of that place expression.

   Built from the same predicates as `capture.rs` (`place_root_of`, the receiver sets), not read
   from `change_sites`: that index drops the sites an E0410 report names, and spans the assignment
   target, not the statement. Each change also records whether it sits inside a function literal
   that does not enclose the `var`'s declaration (a *closure change*).
3. **When a fact holds.** `narrow` walks up from the read `U` as today. Each fact source (the
   `if` condition, the `&&`/`||` left operand, the `match` scrutinee, a never-guard statement) is a
   node `K`. For a `var`, the facts from `K` are used only when all hold:
   - no change point `p` with `K.start <= p < U.start`, except a change that cannot run on the way
     from `K` to `U`: one in the other branch of an `if` (or `else if` chain) that encloses `U`, or
     in the body of a different arm of a `match` that encloses `U` (an earlier arm's guard still
     counts, it runs). Found by the lowest common ancestor of the change and `U` (VN-9);
   - no loop (`ForStmt`, `WhileStmt`, `WhileLetStmt`, `LoopStmt`) met on the walk between `U` and
     `K` (it encloses `U` but not `K`) holds a change of the `var` anywhere in it (condition and
     body), before or after `U` in the text;
   - no `DeferStmt` is met on the walk between `U` and `K`: a deferred call's arguments are read
     when it runs, at block exit (RS-17), after whatever follows it (VN-8);
   - the `var` has no closure change that lacks E0420 (VN-3).
   A guard inside the loop, with the change later in the same body, still narrows: the guard runs
   again each iteration (the G1 cursor idiom `while … { if s >= 0 { need(s) }; s = s - 1 }`).
4. Closures capture by value (DOC-SPEC 5), so a read inside a function literal sees the value at
   creation; the span rule covers it with no special case.
5. **The declare-the-type fix**, in `e0700`, only for `Fail::Int`, when: the leaf is a `NameExpr`
   naming a `VarStmt` local; the `var` has no type annotation or is annotated `Int`; the type can
   be named where the `var` is (same naming as the `.of` fix, `head_name`/`name_of`); and the fix
   would leave no new E0700 at the `var`'s other sites (VN-6): the initializer's interval lies in
   the refused type `R`'s range, every change of the `var` is an assignment whose right side's
   interval, computed with the `var` read as `R`'s range (no narrowing, no memo pollution: an
   assumption consulted by `Prover::name`, with memos swapped as `swap_mode` does), lies in `R`'s
   range, and there is no `mut`/`take` argument or `mut self`/`take self` receiver change at all.
   Edit: insert `: R` after the name, or replace `Int`. Applicability `review`, placed **first**
   (VN-7). So `var i = 0 … i = i + 1 … need(i)` gets `var i: Natural = 0`; `var start = -1` does
   not, nor `var p = 5; p = p + 1; pct(p)` at `Pct = Int in 0..=100`, nor a `var` passed `mut`.
6. The module header (line 10) and `Prover::name`'s comment say a `var` is narrowed until it
   changes. `docs/diagnostic-names.md` gains the fix if it lists E0700's fixes.

Cost: the change index is one walk of the function per `var` read through `narrow`, memoized; the
loop check reuses it (range query by span). No change to `MAX_LOOK`/`MAX_NEST`.

## Errors and recovery

Only E0700 changes: fewer reports (guarded `var` reads) and one more fix. No new code. A `var`
assigned in a function literal is already `closure-capture-immutable` (E0420) at the literal; the
E0700 at a guarded read of it would be a cascade of that root cause (see VN-3).

## Spec gaps

| ID | Question | Choice | Why sound |
| --- | --- | --- | --- |
| VN-1 | Where an assignment ends a fact | At the end of the statement; its right side still sees the fact | The write happens after the right side is evaluated |
| VN-2 | A change inside the guarding condition | Kills the fact even when it precedes the comparison (`if s < 0 \|\| bump(mut s) { return 0 }` is E0410 plus E0700) | Conservative; facts only ever widen |
| VN-3 | "A `var` that any function literal assigns is never narrowed" vs E0420 | Every function literal that assigns or passes `mut` a captured `var` is E0420 (builder confirms for `group`/`within`/`shielded`/`spawn` bodies). A closure change that carries E0420 is ignored by narrowing, so a guarded read gets no cascade E0700; one that does not carry E0420 (if any form allows it) makes the `var` never narrowed | Every such program is rejected at the literal; if a form is legal, the literal rule applies |
| VN-4 | A `var` declared and assigned inside the same literal | Narrowed like any `var`: it is that literal's own local, not a captured one | Same span and loop rules apply inside the literal |
| VN-5 | `mut` parameters | Not narrowed (unchanged) | The spec extends narrowing to `var` only; never narrower is sound |
| VN-6 | "Declaring the type would clear it" | Offered only when the declared type leaves no new error: initializer and every assignment's right side fit with the `var` read at `R`; no `mut`/`mut self` change; every other read sealed (operator operand, assignment target, argument to a non-generic package function) | A fix that, applied, moves the report elsewhere does not clear it |
| VN-8 | A read inside `defer` | Gets no facts from a guard outside the `defer` | Its arguments are read at block exit, after later changes (RS-17) |
| VN-9 | A change in a branch that cannot run before the read | Ignored: the other branch of an enclosing `if`, a different arm body of an enclosing `match` | Exactly one branch or arm body runs |
| VN-10 | Which calls change a `var` | `mut`/`take` arguments and `mut self`/`take self` receivers (no marker at the call, DOC-SPEC 5) | A receiver change is a change the spec's list leaves implicit |
| VN-11 | A read in a `for` iterable | Not inside that loop: it runs once, before the body | Evaluated before any change in the body |
| VN-7 | Fix order | Declare-the-type first, then `.of`, then clamp | It removes the cause rather than converting at each use |

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0139-var-narrowing` | accepts | guarded `var` read (`if start >= 0 { need(start) }`); `&&` right side; `||` false branch; `!`; early-exit `if … { return }`; literal and range `match` arms; `s = need(s)` under a guard (VN-1); a write in the other branch (VN-9); a fact from before a loop whose body never changes the `var`; guard inside a loop whose body later changes the `var`; a closure created under the guard, read after a later change (capture by value); `var i: Natural = 0; i = i + 1`; `var` declared and assigned in a literal (VN-4) |
| `check/1495-var-narrowing-ends` | rejects E0700 | read after an assignment; after `bump(mut s)`; after a `mut self` method (VN-10); fact from before a loop whose body changes the `var` after the read; a change in a `while` condition; a read in `defer` before a later assignment (VN-8); never-guard then assignment then read; `var i: Natural = 0; i = i - 1` |
| `check/1496-var-assigned-in-closure` | rejects E0420 only | a guarded read of a `var` a literal assigns: E0420 at the literal, no E0700 (VN-3) |
| `check/1497-var-declare-type-fix` | rejects E0700 | fix offered first for `var i = 0 … i = i + 1` at `Natural` and for `var p: Int = 5` at `Pct`; not offered for `var start = -1`, a `let`, `var p = 5; p = p + 1` at `Pct`, or a `var` passed `mut` (VN-6) |

Cases written against a user function `fn need(n: Natural) -> Natural`, not std `slice` (D-52
changes its parameters). Expected flips in existing cases: none known; `check/1370`'s `from_var`
(`if m < 50 { return m }` at `Pct`) stays refused, since `m` is still unbounded below, and its
`n` initializer does not fit, so no new fix.

## Seen, not filed

- The path form `Bump.bump(s)` of a `mut self` method is not recorded as a `mut` receiver by the checker and does not change `s` at run time; narrowing is sound for today's behaviour, and picks it up if `mut_receivers` ever records it.

## Review

- spec-reviewer (round 2, 59ba7694): ship
- rust-reviewer (round 2, 59ba7694): ship
- spec-reviewer (review, 5c5f7da0): fix-then-ship — 3 MAJOR (VN-6 flowing reads, Never-block changes apart, VN-9 rejects) and 3 MINOR fixed in 871fed9f
- rust-reviewer (review, 5c5f7da0): fix-then-ship — 2 MAJOR (declare-fix memo, loop-kind and closure-form cases) and 3 MINOR fixed in 871fed9f
- spec-reviewer (design): fix-then-ship — BLOCKER (defer read) fixed as VN-8; 3 MAJOR fixed (VN-9 other branch, receiver case VN-10, added accept and reject cases); MINOR fixed (VN-6 stricter fix)
