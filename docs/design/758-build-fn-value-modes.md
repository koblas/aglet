# 758: compile function values with a `mut` or `take` parameter

**Implements:** DOC-SPEC 15 (`agl build`, its `mut` and `take` parameter rows, call depth), DOC-SPEC
13 closures; decisions SL-23, CL-10, ST-15, BK-4, BK-35, BK-46, BK-50. **Status:** built

## Scope

`agl build` compiles, as values, and calls through values:

- a named function and a lambda whose parameters are any mix of read, `mut` and `take`;
- the stream makers `Reader.over`, `Reader.sized` and `Writer.over` used as values (ST-15), over
  `Memory` and over a package source or sink.

Left out: any other std function used as a value keeps BK-4's refusal ("a function used as a
value is not compiled yet"), below the issue bar (see *Seen, not filed*). A constructor as a value stays refused.

Already working before this slice, and kept working across the convention change (regression
cases): a lambda with a `take` parameter through a value (the lambda prologue `own_slot`s it).
The parser takes only a name after `mut`/`take` in a lambda, so no pattern case exists.

## Design

**Types carry modes.** `agl_ir::ValTy::Fn` becomes `Fn(Vec<(Mode, ValTy)>, Box<ValTy>)`.
Lowering (`agl-check/src/lower/valty.rs`) keeps each parameter's mode instead of turning a
non-read function type into `ValTy::Other`. Modes are part of type equality, as SL-23 makes them
part of the checker's type. Sites that only ever see read functions (`List.map`, `task.spawn`,
seq thunks) read the types and ignore the modes; `show_ty` writes `fn(mut T) -> R` as the program
does (BK-50). `LambdaTypes` carries the lambda's parameter modes beside its types.

**One calling convention for every function value**, extending the read one
(`(ptr env, i32 site, args...)`, `closure.rs` `apply_at`) with the direct call's per-mode rule
(`emit.rs` `call`, design 714):

| Mode | Caller passes | Who releases |
| --- | --- | --- |
| read | the value | the caller, after the call (held, as now) |
| `mut` | `ptr` to the caller's place slot (`place_slot`), as a direct call does | the slot's owner; a callee that assigns the parameter releases the old value, as a named function's `mut` parameter does |
| `take` | the value, made owned (`own`, BK-15) | the callee (`own_slot`), as a direct call |

- `call_value` takes `Arg::Mut` through `place_slot` and `take` arguments through `own`, then
  `apply_at` emits per mode. A `mut` argument is in place, as CL-10 and DOC-SPEC 15's `mut` row
  say for a call by name: after a stop the place holds what the callee left.
- **`take` arguments on unwind.** `apply_at` gives `call_eh` the taken holds as `given`, as the
  direct call does (`emit.rs` `call`): once the call is made the callee owns them, so a trap in
  the callee does not release them again in the caller; a trap before the callee owns them (the
  depth push) leaves them the caller's to abandon.
- **Who counts the frame.** `agl run` counts a frame (call depth, `calls` limit, stack) for a
  named function or lambda called through a value, and none for a std function value
  (`Callable::Std` calls `native` directly). The call site cannot tell which from `ValTy::Fn`, so
  the value says: a std maker value's env is a sentinel `@agl_std_env` instead of
  `null` (below). When the function type has a `take` parameter (every maker does; every helper that
  calls values, `List.map`, sort, seq, task bodies, `Locked.with`, takes read or `mut` types, so
  makers reach only `apply_at` from `call_value`), `apply_at` compares the env with the sentinel
  and skips the push and its pop on that path. Every other call keeps pushing in the caller
  exactly as now, so the depth cases (0054, 1035, 1043, 1053, 1085, 1087, 1088) are unchanged,
  and a push trap leaves the taken arguments the caller's to abandon (the holds are given to the
  callee only by the call itself).
- `thunk` (`@k<id>`) forwards each parameter in its mode: `ptr %aN` for `mut`, the value for
  read and `take`. `mut_thunk`/`@km<id>` is then the same function and is folded into `thunk`;
  `Locked.with` takes `@k<id>`.
- `lambda_prologue`: the `by_ref` special case for `Locked.with` becomes the general rule. Each
  `mut` parameter must bind a name (the checker's CL-3 rule) and is `ptr %s<slot>`, owned and
  mutable; each `take` parameter's bound slot is `own_slot`ed, so the lambda releases it (as
  today). `Lam.mut_param` goes away. The emit refusal "a `mut` parameter of a lambda" goes away.
- Captured and taken captures (BK-46, design 729) are unchanged: the `take` parameter mode is
  about arguments, not captures.

**Std makers as values.** Lowering records the value's own type on `Expr::StdFunc` (a new
`ty: ValTy`), so an unannotated use needs no expected type. For a maker, the emitter writes a
helper thunk `@h<k>` (`Helper::Maker`) (one per op, stream implementation and type), `(ptr env, i32 site, take src[,
i64 size])`, whose body is what `stream_member` emits for the direct call with `source` set from
`StdFunc.stream`. Its value is `{ @h<k>, @agl_std_env }`. The sentinel is a module-private global whose count
word is `STATIC_COUNT` and whose drop is null: retain, release and the crossing walk already skip
a static count (`agl-rt` `count.rs`), so nothing in `agl-rt` changes. A maker value
is then a capture-free value for counting, copied, passed and dropped freely. It pushes no frame, as `agl run`
(`eval.rs` `Callable::Std`). The makers cannot trap once checked (`Reader.sized`'s size is
`Positive`, proved by the checker), so no site is reported from inside the thunk.

## Errors and recovery

No new diagnostics. What stays refused uses BK-4's message and status 2 before anything is
written: a non-maker std function as a value; a constructor as a value.

## Spec gaps

The `mut` and `take` conventions are DOC-SPEC 15's rows and CL-10; not gaps.

- **BK-54**: a call through a function value counts a frame where `agl run` does: one for a
  named function or lambda, none for a std maker value (call depth, the `calls` limit, the stack
  of a report), told apart at run time by the value's sentinel env.
- **BK-55**: a std maker as a value compiles as a thunk over the direct call, over the source or
  sink ST-15 picks; its env is a static-count sentinel, so counting treats it as capture-free; any
  other std member as a value stays refused (BK-4). BK-50's pin of a
  function type written as the program writes it moves from `0131` to a unit test of `show_ty`
  over `fn(mut T) -> R` and `fn(take T) -> R`, unless a `build-stderr` case still prints one.

## Conformance plan

Numbers from `next-case.sh`. All `agl-run` cases compare output, status and the leak check in
both builds.

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `agl-run/0131-build-mut-fn-param-value` (renamed from `-not-built`, `build-stderr` dropped, off `build-skip`) | accepts | lambda `mut` param through a value (DOC-SPEC 15 `mut` row, CL-10) |
| `agl-run/0121-build-stream-maker-value` (renamed, off `build-skip`) | accepts | `Reader.over` as a value over `Memory` (ST-15, BK-55) |
| `agl-run/0151-build-fn-value-modes` | accepts | named fn and lambda with read + `mut` + `take` params as values; a `mut` param assigned whole (old value released); `Locked.with` with a named fn and a lambda still works |
| `agl-run/0152-build-take-fn-value-resource` | accepts (regression + new) | `take` of a resource (`Reader`) and of a `Task` through a named-fn value and a lambda value, a place and a made argument, consumed and ignored; leak check clean; a value made and never called leaves the resource with the caller |
| `agl-run/0153-build-stream-makers-as-values` | accepts | `Reader.over`, `Reader.sized`, `Writer.over` as values over a package source and sink, copied, passed as arguments, dropped at scope end, captured by a `spawn` literal: leak check clean, no count error |
| `agl-run/0154-build-maker-value-at-call-limit` | accepts | `calls = 1`: a maker called through a value counts no frame (BK-54), prints as `agl run` |
| `agl-run/1122-build-take-fn-value-traps` | rejects (trap) | named fn and lambda through values, a taken `Reader` argument, callee overflows: same report and stack as `agl run`, leak check clean, no count error |
| `agl-run/1123-build-take-fn-value-depth` | rejects (trap) | a named fn with a `take` parameter through a value at the `calls` limit: StackOverflow at the same site as `agl run`; the caller abandons the argument, leak check clean (BK-54) |
| `agl-run/1124-build-mut-fn-value-trap-after-assign` | rejects (trap) | a named fn through a value assigns its `mut` param whole, then overflows: report as `agl run`, no double release |
| `agl-run/0156-build-with-fn-value`, `1128-build-with-fn-value-traps` | accepts / rejects (trap) | `Locked.with` of a local or parameter function value (BK-56, amends BK-44) |
| `agl-run/1129-build-take-lambda-value-traps`, `1130-build-mut-lambda-value-trap-after-assign` | rejects (trap) | the lambda paths of 1122 and 1124 |
| `agl-run/0155-build-std-fn-value-not-built` (a build-only refusal: `agl run` exits 0, so `0NNN` by C-4) | rejects under `agl build` (`build-stderr`) | a non-maker std function as a value is still refused (BK-4, BK-55) |

## Seen, not filed

- A constructor as a value (`let f: fn(Int) -> Option<Int> = Some`) is refused by `agl build`;
  once built it needs BK-54's no-frame rule too.
- Any std function other than a maker as a value (`math.gcd`) is refused by `agl build` (BK-4,
  `0155`); lowering gives it no type yet (`StdFunc.ty` is `Other`).

## Review

- spec-reviewer (design, rounds 1-2): fix-then-ship — frame count, `take` unwind, BK-50 pin, sentinel counting folded into the note before code
- spec-reviewer (review, 16efb540): fix-then-ship — 1 MAJOR (`Locked.with` of a value unpinned, BK-44 stale) and 2 MINOR case gaps fixed in 90aee695; BK-56 added
- rust-reviewer (review, 16efb540): ship — 2 MINOR doc fixes in 90aee695; maker dispatch duplicated in `maker_body` and `stream_member`, kept (one place to change if a fourth maker comes)
