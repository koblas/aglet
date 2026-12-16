# 778: std functions and constructors as values under `agl build`

**Implements:** DOC-SPEC 15 lowering table (function values), constructors as values (spec line
"may be used as a function value"). **Decisions:** BK-4, BK-30, BK-35, BK-54, BK-55, BK-56. **Status:** built

## Scope

`agl build` compiles a std function used as a value (`let g: fn(Int, Int) -> Natural =
math.gcd`, `xs.map(string.trim)`) and a one-field constructor used as a value (`Some`, `Ok`,
`Err`, a package variant `Sq`), so the binary matches `agl run` (BK-35): output, traps and their
stacks, return traces, the `calls` limit. One mechanism for every std member, not a list. Stream
makers keep their BK-55 helper. Methods are not values (`Int.abs` is `call-method-receiver-missing`
in the checker), so nothing here concerns them.

Out of scope, refused (BK-4) and pinned: a std value whose direct call `agl build` refuses
(`json.parse`); a constructor or std value whose parameter type holds a resource, which the
checker lets have two owners (#786); a member whose emission bakes its site into a generated
helper (`task.each`, #788), see *Sites*. No module-level std function and no constructor has a `mut`
parameter, and `ord` members are all methods, so neither reaches a value; the thunk refuses a
`mut` parameter rather than build dead code.

## Design

**Types (agl-check).** The type pass records, for a node that names a std member or a
constructor and is used as a value, the type it gives that node in a new `Facts.value_tys:
HashMap<u32, Ty>`, settled at the end as `lambda_tys` is (`infer.rs` after `drive`). Lowering:

- `std_value_ty` reads it for every member other than the makers (which keep their code): a
  settled `Ty::Fn` becomes `ValTy::Fn` through `valty::val_ty` and `valty::ir_mode`. No record,
  or one with `Unknown`, stays `ValTy::Other(reason)`. Type parameters of the enclosing
  function are substituted per instance through `self.ty`, as every other lowered type is
  (`fn wrap<T>(x: T) { let s: fn(T) -> Option<T> = Some … }` at `Int` and at `String`).
- `Expr::CtorFunc` gains `fn_ty: ValTy`, filled the same way; `agl-interp` ignores it.

**Emission (agl-llvm, `emit/closure.rs`, `emit/helper.rs`).** Two helper kinds, keyed with the
function type as every helper is:

- `Helper::StdValue { op, ord, codec, stream, overflow }`: a thunk `@h<k>(ptr %env, i32 %site,
  params…)` whose body is a frame of its own with one slot per parameter, and the direct call
  `Expr::Std { op, args: [Local(0), …], … }` emitted through the same `Fn::std` the program's
  own calls use. A `mut` parameter is the caller's place, as a lambda's `mut` slot is.
- `Helper::CtorValue { ty, targs, variant }`: the same frame around `Expr::Construct`; for
  `Result.Err` it is `ErrAt { from: None }` over that construct, so the return trace starts at
  `%site * SITE_KINDS` as `agl run`'s `trace::start_if_missing` starts it at the call, and never
  continues a matched arm's trace.

The value is `{ @h<k>, STD_ENV }`. Arguments stay the caller's (Read mode); a constructor
retains what it stores, as `construct` does for a local. A parameter type that may hold a resource
is refused before the helper is made (BK-30 resources are not counted, #786): one that is or
contains a declared `resource` or foreign type, a std resource, a task, or a type parameter
(`Env::may_hold_resource`). Checked code settles the rest: a type not declared `resource` holds
one only through what it carries (E0422, MC-11), so sums are walked through their payloads and
unions through their members, and a function type holds none at any depth (DOC-SPEC 10 rule 7).

**Sites.** `agl run` gives the native and `Value::built` the `loc` of the call through the value.
The thunk's `Expr::Std` and `Expr::Construct` carry a sentinel `Loc`, `Loc::DYNAMIC`, and the
body sets `Fn`'s *dynamic site* to `%site`. Every place that turns a `Loc` into a run-time site
goes through one `Fn` function that gives `%site` for the sentinel; `Module::loc` of the
sentinel is a refusal (BK-4), so an emitter that bakes a site constant into a generated helper
(`emit/task.rs` `@each`, `chan.rs` `with_call`) refuses instead of reporting the naming site.
The thunk refuses what was set while its body was emitted; the sentinel seen anywhere else
refuses the whole module, so it never fails open as site 0.
Lists and seqs that apply a value already pass the caller's site (`apply_at`, BK-17).

**Frames (BK-54 widened).** `agl run` counts no frame for any std or constructor value
(`eval.rs` `call_value`). `apply_given` now tests `env == STD_ENV` for every function type, not
only one with a `take` parameter: the push and the pop are skipped for it. The cost is one
compare and branch per call through a value.

**Refusal.** A member whose direct call is refused when its thunk body is emitted is refused at
the location of the value's first use: the helper key does not carry a `Loc`; `helper_queue`
records `m.site` when the helper is first queued (`emit/helper.rs`), and the first refusal wins.
The message is the direct call's own reason, so it names what is missing. A `ValTy::Other` type
is refused at the value with the reason lowering gave (`a constructor as a value over a parameter
that may hold a resource`, `` `json.parse` as a value ``); any other non-function type keeps
`a function used as a value`. `value_body` also refuses, defensively, a parameter that is not
Read, a `Never` return and a std entry that does not exist; no case reaches these.

Other frame pushes (`with_call`, `@task`, `@each`) never see a std value: they call a function
value only through `apply_given`, or refuse it (above).

## Errors and recovery

No diagnostics: the checker is unchanged apart from recording types. Build refusals stay BK-4
(`agl: … is not compiled yet`, status 2, nothing written).

## Spec gaps

None in the language. Recorded as BK-63: a std or constructor value is a
thunk over the direct call with environment `STD_ENV`, called with no frame for any function
type; its traps and return traces carry the caller's call site. `Err` through a value always
starts a new trace at the call, never continuing a matched arm's (the spec's trace rule names
only an `Err(…)` expression; this follows `agl run`). Refused: a value whose direct call is
refused, whose parameter holds a resource (#786), or whose call records a constant site.
Extends BK-54 and BK-55; BK-55's "Any other std function as a value stays refused" is replaced.

## Conformance plan

`math.gcd`, `math.lcm` and a newtype constructor are refused as values with their direct call's
reason: their direct calls are not compiled yet. The cases use members that are.

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `agl-run/0155-build-std-fn-values` (renamed, leaves `build-skip`) | accepts | `time.hours`, `time.minutes`, `time.seconds`, `string.debug`, `Some`, `Ok`, `Err`, a package variant, a generic variant `Full`, a one-field record: stored, in a list, through `map`, through a generic function, inside a generic body at two types |
| `agl-run/0190-build-std-fn-value-at-call-limit` | accepts | `calls = 1`: a std value and a constructor value, no `take` parameter, count no frame |
| `agl-run/1164-build-lambda-value-at-call-limit` | rejects (trap) | its twin: a lambda of such a type still counts a frame |
| `agl-run/1160-build-std-fn-value-trap` | rejects (trap) | `time.hours` overflowing through a value traps at the call's site |
| `agl-run/1162-build-std-fn-value-trap-in-map` | rejects (trap) | `time.hours` in `List.map` traps at the `map` call |
| `agl-run/1163-build-std-fn-value-trap-in-seq` | rejects (trap) | `time.hours` in a seq `map` traps at the iterable (BK-17) |
| `agl-run/1161-build-ctor-value-error-trace` | rejects (status 1) | `Err` through a value: the trace starts at the call |
| `agl-run/1166-build-ctor-value-arm-trace` | rejects (status 1) | `Err` through a value in an `Err` arm starts a new trace |
| `agl-run/0164-build-json-parse-value-not-built` | refused | `json.parse` as a value: the direct call's reason, at the value |
| `agl-run/0165-build-resource-ctor-value-not-built` | refused | `Some` over a `Reader` (#786) |
| `agl-run/1165-build-task-each-value-not-built` | refused | `task.each` as a value: a constant site (#788) |

A parameter of function type is not counted as holding a resource: its environment is counted
(BK-15). Every other parameter type must be known free of resources. Inside a thunk, a site
the emitter would bake as a constant is refused rather than mapped to `%site`; only traps,
`ErrAt` and calls through values use the caller's site.

## Seen, not filed

- `decisions.md` reuses case numbers (`0160` twice; `1122`–`1124` under BK-53 and BK-54).
- `Err` as a value against `fn(Bad) -> Result<Int, Bad | Worse>` is `type-value-mismatch`.
- No `SITE_LABELS` kind for `parse`/`decode`; a std `Err` through a value needs one once `json`
  compiles.

- A newtype over a resource without `resource` (`type H = new stream.Reader<…>`) passes
  `agl check`, while the same field in a record is `resource-storage-forbidden`.

## Review

- spec-reviewer (design): fix-then-ship — 1 BLOCKER (resource ctor value, refused, #786), 6 MAJOR
  (dynamic sites, `Err` trace, generic bodies, ctor kinds, trap paths, 1137), 3 MINOR, all
  taken into the note and cases.
- spec-reviewer (review, 132a29e8): fix-then-ship — 1 MAJOR (`Unknown` read as a resource,
  over-refusing sums and unions) fixed in 75d97793 with cases in 2f34d517; 2 MINOR fixed
  (BK-54/55 records via BK-63, note's refusal text).
- rust-reviewer (review, 132a29e8): ship — 3 MINOR fixed in 75d97793 (`Err` test aligned with
  lowering, helper destructuring, stray sentinel refused).
- spec-reviewer (review round 2, 2f34d517): ship.
