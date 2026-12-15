# 762: the rest of `std.time` under `agl build`

**Implements:** DOC-SPEC 13 (`std.time`), DOC-SPEC 15 (`agl build`); decisions SM-3, SM-5, BK-4, BK-35. **Status:** built

## Scope

Design 712 compiled `Clock.now`, `Clock.sleep`, `time.ms`, `time.seconds`, `Instant.since`,
`Duration.to_ms`, comparison, `Duration` `+`/`-`/`Show`/`string.debug`. This slice compiles the
rest of `std.time` (`crates/agl-check/std/time.agli`) so that compiled output, status and stderr
equal `agl run`'s (BK-35):

- `time.ns`, `time.us`, `time.minutes`, `time.hours`, `Duration.times`, `Duration.to_seconds`;
- `Instant.plus`, `Instant.minus`, `Instant.to_rfc3339`, `time.parse_rfc3339`;
- `string.debug` of an `Instant` (and of any value holding one: list, record, `Option`, map key).

`Clock.after` is already compiled (#734). No direct call of a `std.time` member stays refused after
this slice; a `std` function used as a value is still refused, as any function value is.

## Design

Representation is unchanged: `Instant` and `Duration` are `i64` nanoseconds; an `Instant` counts
from 1970 UTC, the origin 712 chose (`agl-rt` `cap.rs` `start_clock`).

**Arithmetic, in `agl-llvm` `emit/cap.rs`.** New `cap_member` arms:

| Member | Lowering | Mirrors `agl-interp` `natives/time.rs` |
| --- | --- | --- |
| `ns` | the count itself | `count * 1` never overflows |
| `us`, `minutes`, `hours` | checked `mul` by 1e3, 6e10, 3.6e12 | `checked_mul`, then `in_range` |
| `times` | checked `mul` of self by count | same |
| `to_seconds` | `sitofp` to `double`, `fdiv` by 1e9 | `ns as f64 / 1e9`; `i64`→`f64` rounds as `i128`→`f64` does for any `i64` |
| `plus`, `minus` | checked `add`/`sub` | `checked_add`/`checked_sub`, then `in_range("Instant")` |

`checked()` takes the result `ValTy` as a parameter (today it hard-codes `ValTy::Duration`) and
names that type in its message, so `plus`/`minus` return an `Instant` value (printed, debugged and
called on as one) and their overflow traps `Overflow: the result does not fit `Instant`` at the
call, as the interpreter does. `since` keeps `Duration`. `ns` retags its `Int` argument as a
`ValTy::Duration` value. The trap path and frames are the existing ones (1058).

**RFC 3339, in `agl-rt`.** New `src/time.rs` (no_std, no dependency), a line-for-line port of
`agl-interp` `world.rs` `to_rfc3339`, `parse_rfc3339`, `civil_from_days`, `days_from_civil`,
`days_in_month`, computing in `i128` as the interpreter does:

- `agl_rt_to_rfc3339(out: ptr, ns: i64)` writes the `Str`, as `agl_rt_show_duration` does;
  lowered through `text_call`.
- `agl_rt_parse_rfc3339(out: ptr, text: ptr) -> i1` returns `false` for bad text and for a time
  outside `i64` nanoseconds (SM-5), else writes the `i64`; lowered as `Env.get` is, through
  `option(ValTy::Instant, …)`.

**`string.debug` of an `Instant`.** `printed` (`emit.rs`) stops refusing `ValTy::Instant` and
calls `agl_rt_debug_instant(out, ns)`, which writes `time.parse_rfc3339("<to_rfc3339>")` (SM-5,
`agl-interp` `value.rs` debug). The text needs no escaping: `to_rfc3339` writes only digits,
`-`, `:`, `.`, `T`, `Z`. The unit test in `emit.rs` that pinned the refusal (`a_queued_printer_refuses_at_the_expression_that_asked_for_it`)
is retargeted at a printer that still refuses (a `Seq` or a newtype).

The interpreter stays the reference; no interpreter change.

## Errors and recovery

No new diagnostics or codes. Runtime traps: `Overflow` from `us`, `minutes`, `hours`, `times`,
`plus`, `minus` with the interpreter's text and frames. `parse_rfc3339` never traps.

## Spec gaps

None new: SM-3 fixes the text both ways and SM-5 the range, the trap and the debug text. One
record row (BK-53, "Amends BK-31", add-only) states that compiled `std.time` is complete and RFC
3339 text is produced by `agl-rt` mirroring `agl-interp`, pinned by the cases below.

## Conformance plan

Expected files come from `agl run`; build_suite then checks the build matches them.

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `agl-run/0047-build-time-rfc3339-not-built` | accepts (off build-skip) | `to_rfc3339` of `now` |
| `agl-run/0052-build-instant-debug-not-built` | accepts (off build-skip) | `string.debug` of a list of `Instant` |
| `agl-run/0151-build-time-members` | accepts | every constructor, `times`, `to_ms` of negative, `to_seconds` (`1.5`, `0.001`, negative), `plus`/`minus`, `to_rfc3339` with zero and nonzero fraction and before 1970, `parse_rfc3339` with `t`, space, `z`, `+02:00`, `-05:30`, 1–9 fraction digits, 29 Feb 2024; both `i64` ends to the nanosecond and an offset that lands on the last second; `None` for `yesterday`, 2023-02-29, 2024-02-30, `23:59:60`, `24:00:00`, `.` with no digits, ten digits, trailing text, `+24:00`, `+02:60`, `+02:0`, `+0200`, fullwidth `Ｚ`, missing offset, one nanosecond past either end, years 1600 and 2300; `string.debug` of an `Instant`, direct `plus`/`minus` results, `Option<Instant>`, a record field, a `Map` key and a `Set` element; `Ord` and `==` of parsed instants |
| `agl-run/1122-build-instant-plus-overflow` | rejects (trap, status 101) | `plus` past the last `Instant`: `the result does not fit `Instant`` |
| `agl-run/1123-build-duration-hours-overflow` | rejects (trap, status 101) | `time.hours` of a huge count: `the result does not fit `Duration`` (`us`, `minutes` share the arm) |
| `agl-run/1124-build-instant-minus-overflow` | rejects (trap, status 101) | `minus` before the first `Instant`: names `Instant` |
| `agl-run/1125-build-duration-times-overflow` | rejects (trap, status 101) | `times` past the range: names `Duration` |
| `agl-run/1126-build-instant-since-overflow` | rejects (trap, status 101) | `since` between parsed ends of the range: names `Duration` |
| `agl-run/1127-build-duration-minutes-negative-overflow` | rejects (trap, status 101) | `minutes` below the range: names `Duration` |

Case comments in 0047 and 0052 are rewritten: they now say what they pin, not that they are
refused. Their names stay (C-6: the name is the case's identity).

## Deferred

- `Io.elapsed` is still refused under `agl build` (an `Io` member, DOC-SPEC 11, not `std.time`): #767.

## Seen, not filed

- Design 712 and `cap.rs`'s header say `time.seconds` is refused, but `cap.rs` compiles it. This
  slice rewrites `cap.rs`'s header; design 712 is a record of its time and stays as written.

## Review

- spec-reviewer (review, 17c76d10): fix-then-ship — 1 MAJOR (`since` overflow unpinned, now 1126) and 3 MINOR (negative constructor overflow, now 1127; `to_seconds` past 2^53 and run-time-built parse text, now in 0151) fixed in the fix pass
- rust-reviewer (review, 17c76d10): ship — 2 MINOR (port cross-reference comments, `write_rfc3339` separators) fixed in the fix pass
- spec-reviewer (design, note draft): fix-then-ship — 3 MAJOR (result type of `checked()`, missing `minus`/`times` trap cases, map-key debug) and 3 MINOR (boundaries, BK-31 amendment, offset/byte inputs) all folded into this note and the cases
