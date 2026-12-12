# 712: compile capabilities, resources and `defer`; unwind traps

## Scope

`agl build` gains:

- **Trap unwinding** (DOC-SPEC 15 Trap row, "The operating system and foreign code", spike bullet
  "Traps"; GT-2, GT-15). A trap unwinds through `invoke` and `cleanup` landing pads that run the
  frame's scope releases, and stops at `main`'s entry, the only isolation boundary until tasks
  (#711). Supersedes BK-5 and the BK-23 departure: the zero-live check now covers trap cases.
- **Resources** (DOC-SPEC 10 rules 2, 3, 5, 6). User `resource type`s, `take self` finishing
  methods, and the abandon action at the end of an unfinished scope and on every failure exit.
- **`defer`** (DOC-SPEC 10 "Defer"; DOC-SPEC 15 `defer` row).
- **Capabilities under the real `Io`**: `Env` (`get`, `platform`), `Clock` (`now`, `sleep`),
  `Log` (the four levels and their `_with` forms), beside `Console.print`; and the `std.time`
  members 0003 uses (`time.ms`, `Instant.since`, `Duration.to_ms`, comparison).

Out: tasks, channels, `select`, `Clock.after`, `Locked` (#711); simulated `Io` (#715);
foreign C (#435); `Fs`, `Net`, `Proc`, `Rand`, `Console.read_line`, `http.serve`, `Secure`:
`agl run` refuses them under the real `Io` (AR-6, AR-8), so there is nothing to match and a
compiled-only version would split the modes with no case to pin it. #720 stays out unless a case
here needs it.

## Design

**Raise.** Traps stay reported where they happen: `agl_rt_trap*` formats the report from the
shadow stack and writes it to standard error at once (the trace is intact there, and no abandon
action produces output today, so the bytes match `agl run`). It then returns instead of exiting.
The compiled trap site follows it with an `invoke` (or `call` where the frame holds nothing) of
`@agl_raise`, a function the emitter defines in IR. `@agl_raise` calls `_Unwind_RaiseException`
on one static exception object (never counted, never in `live`). No Rust frame is on the unwind
path: agl-rt keeps `panic=abort`, so a foreign unwind through a Rust frame would abort. The
exception is static and carries no payload: the report is already written and only `main`
catches (G1). The depth trap in `agl_rt_push` returns a flag, and the compiled caller raises.

**Callbacks from the runtime.** `agl_rt_list_sort` (`OrdBy::Func`) and the tree calls
(`agl_rt_tree_get/insert/remove/from/union/filter`) call compiled code (a package `cmp`, a
closure) through a pointer, so a trap there would cross a Rust frame. The runtime never calls
compiled code directly: it calls an IR thunk the emitter makes for each such target, which
`invoke`s it; the thunk's pad is a catch (nonzero action) that sets the runtime's pending-trap
flag and returns a neutral result. After each callback the runtime checks the flag, frees its
partial work (the half-built tree or list) and returns at once. The compiled caller checks the
flag after any runtime call that takes a callback and raises again from its own frame
(`invoke @agl_raise`). Pinned by the existing `1046-build-trap-in-key-cmp` joining the leak
check.

**Personality.** `agl_rt_personality`, the runtime's own (GT-15), `extern "C"`, no_std: a minimal
LSDA reader (call-site table, ULEB128, the encodings LLVM emits). Search phase: `HANDLER_FOUND`
for a call site with a nonzero action (only the driver has one), else `CONTINUE_UNWIND`. Cleanup
phase: install the call site's pad, if any. Every compiled function with a pad names it. Linking
adds the platform unwinder (`libunwind` in libSystem on macOS; `-lgcc_s` or `-lunwind`, whichever
the CI clang 18 has, on Linux). `rust_eh_personality` stays a stub.

**Catch.** `@agl_program_main` calls `main` through `invoke`; its pad is `catch ptr null`. There it
releases the args and the globals, writes `AGL_RT_STATS`, and exits 101.

**Pads.** A call that can unwind is a call to a compiled AGL function, a closure, or
`@agl_raise`. Runtime calls (allocation included) stay `call`: out of memory keeps BK-24's direct
exit, so no runtime call unwinds. A call becomes `invoke` when the frame holds anything the scope
stack would release at that point; its pad releases exactly what `release_scopes` would for a `?`
exit from there (every scope of the frame, plus held temporaries), runs abandon actions for live
unfinished resources, newest first, then `resume`. Pads are emitted per distinct release set, so
calls with the same live set share one. A value already given to the callee is not in the set,
the same rule the normal exits use. A call inside a deferred call runs during an exit sequence:
its pad releases what is still live there and abandons every resource whose deferred finishing
call has not run yet (`1054`).

**Resources.** Laid out as the record of their fields; never counted as a whole (linear). Built:
a resource as a `let`, a parameter (lent or `take`), a function result, a field of another
resource, and inside `Option`, `Result` or a tuple, each laid out as the record of its fields so
releasing the holder abandons them (`0044`, `0048`). The checker already rejects a resource as a
type argument (`resource-storage-forbidden`). A
finishing method takes the value; the front end proves linearity. At the end of a scope, on a
`?` exit and in a pad, a resource still live and unfinished gets its abandon action: for a user
type, abandon its fields in reverse order (release counted fields, abandon resource fields).
Liveness is static where the checker's paths decide it, with a drop flag only where a path merge
leaves it unknown (finished on one branch; live at `break` or `continue`: `0045`).

**`defer`.** No run-time list. Each block keeps its deferred calls; every normal exit (end,
`return`, `break`, `continue`) emits them inline, innermost block first, newest first, before
the scope releases. Arguments are evaluated when the call runs (RS-17). A `?` exit and a pad run
abandon actions instead. A deferred call with a trailing `?` that yields `Err` ends the function
with that error, as a failure exit: the calls deferred before it, in its block and every outer
block, do not run, their resources are abandoned, and a counted result already in flight is
released. A deferred call that leaves its block another way (ST-14, `return` inside an argument)
is refused under BK-4 (`0043`): emitting an exit inside an exit sequence is the re-entrancy risk.

**Capabilities.** A capability value is the existing `ValTy::Io` token: pointer-sized, an ordinary
argument, never counted. Each operation is an agl-rt call. Env uses `getenv`; Clock uses the
monotonic clock and `nanosleep`; Log writes the interpreter's JSON line to standard error
(escaping and field order copied from `agl-interp` `natives/sys.rs`). These keep BK-2's libc
departure from GT-15; no raw system calls in this slice. `Env.platform` returns the variants the
interpreter does. `Instant` and `Duration` are `Int` nanoseconds; an `Instant` is the wall-clock
time read once at start plus the monotonic time since, the origin `agl-interp`'s `host::Wall`
uses, so a later `to_rfc3339` agrees across the modes. Built: `Clock.now`, `Clock.sleep`,
`time.ms`, `Instant.since`, `Duration.to_ms`, comparison and equality of both (also as record
fields, in `Option`, sorted and as map keys), and `Duration` `+`, `-`, `Show` and `string.debug`
(`0050`, `0051`, `1058`). `string.debug` of an `Instant` is refused (`0052`). Every other `std.time`
member is refused under BK-4 (`0047`).

**Trap cost.** Measured once (macOS, clang -O0, median of 30 runs, process wall time): a trap
raised under 10 000 frames each holding a counted list takes 113.8 ms, against 14.8 ms under
BK-5's direct exit, about 10 µs a frame. On the normal path 0014's binary grows from 449 016 to
450 312 bytes (+0.29%); its 3 ms run is too short to resolve a time cost. Recorded in BK-25.

**Stages** (one builder each, a green gate between): 1 raise, personality, pads, catch, leak
check on trap cases; 2 resources and `defer`; 3 Env, Clock, Log, `std.time`, skip list.

## Errors and recovery

No new diagnostics. A construct still not built stays `agl: … is not compiled yet`, status 2
(BK-4). A failure inside the unwinder (no handler found, a bad LSDA) writes `agl: internal
error: unwind failed` and exits 4, a status no case expects, so a broken unwinder cannot pass
as a trap; it never returns into compiled code.

## Spec gaps

- **G1 Report timing and payload.** DOC-SPEC 9 has the boundary write the report, and DOC-SPEC
  15 gives the exception a typed payload. Here the report is written at the raise and the
  exception is static with no payload: same bytes while no abandon action writes and `main` is
  the only catch. Revisit with #711, where `io.isolate` returns the trap. New BK row, pinned by
  `1052`; it supersedes BK-5 and BK-23's departure.
- **G2 Out of memory.** DOC-SPEC 15 has allocating calls raise `OutOfMemory`. Kept as BK-24's
  direct exit, so no runtime call unwinds. New BK row.
- **G3 Libc and unwinder.** GT-15 wants no libc on Linux and LLVM's unwinder linked in; BK-2
  already departs on libc, and Env, Clock and Log extend it. On Linux the unwinder is whatever
  clang 18 links (`libgcc_s` or `libunwind`), recorded in the BK row.

## Conformance plan

Accepting (`agl-run`, built and run, `live 0`): `0039-build-defer-order` (end, `return`,
`break`, `continue`, nested blocks); `0040-build-resource-finish-and-abandon` (finished, given
away, abandoned at scope end, abandoned on `?`; String and List fields so the leak check sees
them); `0041-build-defer-try-fails` (a failing deferred `?` skips the earlier calls and abandons
their resources; a counted result in flight); `0042-build-log-env-levels` (every `Log` method with
escapes, `Env.get` set, empty and unset, `Env.platform`); `0045-build-resource-paths` (drop flag,
`break`/`continue`, resource as result); `0046-build-defer-skipped-on-failure` (body `?` exit,
failing deferred `?` in an inner block); plus 0003 and 0010 off the skip list.

Rejecting (status 101, `live 0`): `1051-build-trap-releases-frames` (lists live in several
frames, a pending temporary, a closure); `1052-build-trap-abandons-resource` (a live resource
and a pending `defer`: the defer does not run); `1053-build-depth-trap-releases` (depth trap
with counted values held); `1054-build-trap-in-deferred-call` (trap in a deferred call; the
earlier deferred finish does not run, its resource is abandoned). 1050, `1046` (trap in a
runtime callback) and every other status-101 case join the leak check.

Refused, on build-skip: `0043-build-defer-call-leaves`, `0047-build-time-rfc3339-not-built`.

Skip list after: 0005, 1008, 0029 (tasks, #711); 1006, 1009-1014 (not built under `agl run`
either, AR-6/AR-8); 1015 (foreign, #435).

## Seen, not filed

- DOC-SPEC 10 rule 8: a `mut self` resource method that assigns a field runs under `agl run` but
  `agl build` refuses it ("an assignment to a field is not compiled yet").
- Non-UTF-8 `Env.get` under `agl build` matches `agl run` by hand; no case (the `env` file cannot
  carry the bytes).
- `emit/seq.rs` repeats `Fn::reraise`'s pending, release and raise block.

## Departures in the build

- Callbacks: once the pending flag is set, the runtime stops calling back and treats keys as equal,
  returning a count-consistent result the compiled caller releases (BK-27), rather than freeing
  partial work itself.
- The driver's catch releases the args and returns 101; the existing exit path releases the
  globals and writes the stats.
- Pads also release transient places: lists being built, fold accumulators, `Seq` cursors.
- `Instant` and `Duration` have their own lowered types, so no `Int` member applies to them by
  accident. `field_tys` now lays out every std type with a body (`env.Platform`, `json.Value`).
- `guard let Some` is built (0010, `0049`); `guard let Ok` stays refused.

## Review

- spec-reviewer (design): fix-then-ship. 1 BLOCKER (runtime callbacks into compiled code), 5 MAJOR (ST-14 leaving defer, rule 6 layouts, drop-flag case, defer failure-exit cases, `Instant` origin) fixed in the note and cases; 3 MINOR fixed (0041 counted result, exit 4 for unwinder failure, 1050 comment).
- spec-reviewer (review, 6e22f328): fix-then-ship. 4 MAJOR (decision rows, `Duration` refusal pins, resource-position cases, sleep-overflow case) fixed in 2136d78c and BK-25..BK-31; 3 MINOR fixed.
- rust-reviewer (review, 6e22f328): fix-then-ship. 1 MAJOR (untested thunk and long-line branches) fixed in 2136d78c; 2 MINOR fixed; quadratic pads deferred (#726).
- spec-reviewer (round 2, 2136d78c): ship.
- rust-reviewer (round 2, 2136d78c): 1 MAJOR (leak-check exemption hid a direct trap exit), fixed in the final commit.
