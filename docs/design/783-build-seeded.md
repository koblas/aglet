# 783: `rand.Seeded` in `agl build`

**Implements:** DOC-SPEC 12 (SplitMix64 bullet), DOC-SPEC 13 (`std.rand` `Seeded`), DOC-SPEC 15
(`agl build`); decisions RN-1..RN-10, SM-15, BK-4, BK-35, BK-53, BK-61, SIM-11. **Status:** built

## Scope

Compiles every `rand.Seeded` member under `agl build`: `Seeded.from`, `Seeded.from_entropy`
(simulated `main` only), the draws `int`, `float`, `bool`, `bytes`, `pick`, `shuffle`, `split`,
plus `==` and `string.debug` of a `Seeded`, also inside records, tuples, lists and options. The
compiled draws equal the interpreter's bit for bit (BK-35). `agl-run/0166-build-seeded-not-built`
leaves `agl-run/build-skip`.

A draw whose receiver path crosses a boxed field is compiled as #811 compiles a mutating call
there (BK-77, BK-79). Out of scope: `from_entropy` under the real `Io` stays refused in both builds (AR-6). `Seeded` has no `Show`,
`Ord` or codec (E0240, check/1466, E0253), so nothing to compile there.

## Design

**Representation.** New scalar `ValTy::Seeded` in `agl-ir`, the generator's 64-bit state as `i64`
(layout `("i64", 8)`), as BK-53 lowers `Instant`/`Duration`. `agl-check` `lower/valty.rs` maps
`Def::Std("rand", "Seeded")` to it (today it falls to `ValTy::Other`). No reference count
(`own.rs` scalar list). Copying the value copies the stream, as the spec's Data rule asks.

**Equality.** `==` and every structural `eq_at` compare the `i64` (RN-8). No ordering arm: `Seeded`
has no `Ord`, so it is never a `Map` key or `Set` element (check/1466); a `Map` value is.

**Debug.** `string.debug`, contract reports and the nested debug of a containing value print
`rand.Seeded.from(<state as signed Int>)` (RN-8, interpreter `value.rs`), through a new
`agl_rt_debug_seeded(i64, out)` like `agl_rt_debug_instant`.

**Constructors.** `Seeded.from(seed)` is its argument: `Int` is already the seed's 64-bit two's
complement (RN-1); compiles under either `Io`. `Seeded.from_entropy(r)` is `agl_rt_rand_next()`,
one output of the simulated world's stream (RN-2, SIM-11); refused under the real `Io` with
`` `Seeded.from_entropy` is not compiled yet `` (BK-4, AR-6), like the other `Rand` members.

**Draws write back (`mut self`).** Routed in `std` (emit.rs) before the generic path that refuses
an `Arg::Mut`, to a new `seeded_member` in `emit/rand.rs`. The value arguments are evaluated first,
in source order, then the receiver's path comes from `mut_path` and its address from `place_at`
(list.rs, the List mutator precedent of #811, BK-77), which makes each box on the path unique,
outside in, so a copy sharing a box keeps its state (BK-79). The state is a scalar, so nothing is
marked after the write (GT-7). Each extern takes that
pointer and updates the state in place, so the receiver holds the new state after the call as in
the interpreter's `seeded()`. Externs in `agl-rt` `rand.rs`, each building `Gen` from `*state`,
drawing, storing `gen.0` back:

| Member | Extern |
| --- | --- |
| `int(low, high)` | `agl_rt_seeded_int(state, low, high, out) -> i1`; `false` when `low > high`, no state change; the emitter traps `Contract` with SM-15's text (shared with `rand_int`) |
| `float`, `bool` | `agl_rt_seeded_float(state) -> double`, `agl_rt_seeded_bool(state) -> i1` |
| `bytes(count)` | `agl_rt_seeded_bytes(state, out, count)` |
| `pick(items)` | `agl_rt_seeded_index(state, len) -> i64`, −1 and no draw when empty (RN-4) |
| `shuffle(items)` | `agl_rt_seeded_shuffle(state, list, elem_size)` on the fresh copy (RN-4) |
| `split()` | `agl_rt_seeded_next(state) -> i64`, the child's state (RN-5) |
| `Seeded.from_entropy(r)` | `agl_rt_rand_next() -> i64`, through the world stream's lazy-seeding `draw()` |

The existing world-stream externs and these share one body each (`Gen` methods); `rand_pick` and
`rand_shuffle` in the emitter take the index/shuffle call as a parameter rather than being copied.

**Constructor type arguments.** `string.debug((Some(g), [child]))` showed a gap that was already in
`agl build`, `Int` programs included: a generic constructor with no expected type was refused. The
emitter's `construct_inferred` now takes the type arguments from the values of fields declared as a
bare type parameter, and still refuses when one stays unknown. Pinned by
`agl-run/0236-build-option-ctor-without-expected-type`. A fix in lowering (`lower/body.rs`) was
tried first and made `t.equal` report equal `Ok(10)` values as different, so it was reverted.

## Errors and recovery

No new diagnostics. Runtime trap: `Contract` from `int` when `low > high`, same text and exit 101 as
`agl run`. Refusals stay BK-4's single `is not compiled yet` line.

## Spec gaps and choices

- BK-79: `agl build` represents a `rand.Seeded` as its `i64` state; draws update it through the
  receiver's address; `==` compares states; debug via the runtime. Pinned by `run/0075-sim-seeded-all`.
- SIM-30 (amends SIM-11, whose "`rand.Seeded` stays refused" it replaces): compiled `from_entropy`
  draws one output from the world's `Rand` stream, so a later `Rand`/`Secure` draw sees the stream
  moved, as under `agl run`; simulated `main` only. Pinned by `run/0075-sim-seeded-all`. Its
  refusal under the real `Io` is AR-6 with BK-4, no new row (`agl-run/1205`).

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `agl-run/0166-build-seeded-not-built` | accepts, leaves `build-skip`, `build-stderr` deleted | `from` + `int` under the real `Io` |
| `run/0075-sim-seeded-all` | accepts, seed 5 | `from` (incl. `-1`, a large negative), `from_entropy` then a `Secure` draw, every draw, full-span `int`, `bytes(0)`, empty `pick`/`shuffle`, `split`, copy copies the stream, write-back through a local, a `mut` parameter, a record field, and a field of a `mut` record parameter, `==`, `string.debug` alone and nested |
| `agl-run/0235-build-seeded-pure` | accepts | `Seeded` returned from and passed to functions, in a tuple, option, `Map` value and sum-type payload (`==`, nested debug), 50 draws in a loop |
| `agl-run/1205-build-seeded-entropy-real-io-not-built` | rejects, in `build-skip`, `build-stderr` pins `` `Seeded.from_entropy` `` | AR-6 |
| `agl-run/1206-build-seeded-int-contract` | rejects, both builds | `int(low: 6, high: 1)` traps `Contract`, 101 |
| `agl-run/1207-build-seeded-contract-report` | rejects, both builds | a `requires` failure whose report shows a `Seeded` argument (debug route) |
| `agl-run/0236-build-option-ctor-without-expected-type` | accepts | constructor type arguments taken from the payload |
| `agl-run/0237-build-ctor-type-args-unknown-not-built` | rejects under `agl build`, `build-skip` | a constructor whose type argument stays unknown (`Err("x") == r`) |
| `agl-run/0238-build-seeded-boxed-field` | accepts, both builds | a draw through a boxed field (BK-79): the copy that shared the box keeps its state |
| `agl-run/0239-build-ctor-diverging-payload-not-built` | rejects under `agl build`, `build-skip` | `==` on a constructor whose payload leaves; refusal predates this slice |

## Review
- spec-reviewer (design, working tree): fix-then-ship — 2 MAJOR (field of a `mut` parameter case, contract-report case) and 2 MINOR (no hashing, SIM-30 wording) fixed in the note before code

## Review
- spec-reviewer (review, 97a387b2): fix-then-ship — 1 MAJOR (`construct_inferred` refusal unpinned) fixed in 3cacc102/ede7028a; 1 MAJOR out of slice (`ensures` report of a `mut` parameter differs per build) filed as ruling #809; 1 MINOR (boxed-field pin) fixed; after merging #811 the draw through a boxed field compiles (0238 accepts)
- rust-reviewer (review, 97a387b2): ship — 2 MAJOR test gaps and 3 MINOR (refusal text, `rand_text` duplication, `"void"` string) fixed in 3cacc102/ede7028a

## Seen, not filed
- `docs/toolchain/build.md` "What compiles" does not list `rand.Seeded` (or the rest of `std.rand`).
- `agl build` refuses `==` on a constructor whose payload leaves (`agl-run/0239`), which `agl run` runs.
