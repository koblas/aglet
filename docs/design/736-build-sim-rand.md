# 736 (part 2): random numbers under the simulated `Io` in `agl build`

**Implements:** DOC-SPEC 12 (SplitMix64), DOC-SPEC 13 (`Rand`, `std.rand` `Secure`), DOC-SPEC 15
(`agl build`); decisions SM-4, SM-15, RN-1..RN-10, SD-2, SIM-7, AR-6, BK-4, BK-35, BK-50.
**Status:** built

## Scope

#736 is split three ways (part 1 fs + stdin, part 3 net + http + proc). This part compiles, under a
simulated `main` only:

- `Rand.bytes(count)` (the capability's one method);
- `rand.Secure.from(source)`, and `Secure`'s `int`, `float`, `bool`, `bytes`, `hex`, `token`,
  `uuid`, `pick`, `shuffle`.

The compiled draws equal the interpreter's bit for bit for the same seed (BK-35). `run/0014-sim-rand-seeded`
leaves `run/build-skip`.

Out of scope: `rand.Seeded` (a new value type with `mut self` write-back, `==` and `string.debug`,
RN-8; pure, not an `Io` question) stays refused, filed as #783. `Rand` under the real
`Io` stays refused (AR-6).

## Design

**Compile-time gate (BK-4, BK-50, AR-6).** The emitter knows `opts.simulate` (emit.rs, the
globals). Every new arm compiles only when it is `Some`; under the real `Io` the arms return
today's refusal, `` `Rand.bytes` is not compiled yet `` (and `` `Secure.<m>` `` likewise), so
`agl-run/1011-rand-not-built`, `1014-secure-rand-not-built` and `1099-build-rand-param-not-built`
keep refusing with the same text. No runtime `simulated()` branch decides this.

**Routing.** One route line in `std_on` (emit.rs, next to the `cap_member` route):
`("Rand" | "rand" | "Secure", _) => self.rand_member(...)`, in a new module
`crates/agl-llvm/src/emit/rand.rs`. No arms inside `cap_member`, so the parallel fs/net parts merge
cleanly.

**Representation.** `rand.Secure` is the capability it was built from (interpreter:
`Secure.from` returns the `Rand` value). It lowers as the `Io` token, as BK-50 lowers a `Rand`
member; `Secure.from(r)` returns its argument. No new `ValTy`, but `agl-check` `lower/valty.rs` today maps
only prelude `Io` members to `ValTy::Io`; it gains an arm so `Def::Std("rand", "Secure")` (a
parameter, local, or return of type `rand.Secure`) lowers as `ValTy::Io` too. `rand.Seeded` keeps
its current lowering and stays refused (#783).

**Runtime stream (SD-2).** New `crates/agl-rt/src/rand.rs` holds the simulated world's `Rand`
stream: its own SplitMix64, seeded `crate::seed()` at start, apart from the scheduler's stream in
`sched.rs` (interpreter: `World::new` seeds `rand` and `sched` separately from the same seed). A
draw never moves the scheduler's stream, so `trace.json` is unchanged; rand draws are not traced
(SIM-1). The generator is a line-for-line port of `agl-interp` `world.rs` `SplitMix64` (`next`,
`int` in `u128` with the RN-10 zone and the 2⁶⁴ span, `float` top 53 bits, `bool` low bit,
`index`, `bytes` dropping the rest of the last output), with unit tests pinning seed-0 outputs and a
full-span `int(Int.min, Int.max)` draw against values the interpreter produces.

**Externs** (all `agl_rt_rand_*`, single-threaded world, SIM-7):

| Member | Extern | Lowering |
| --- | --- | --- |
| `int(low, high)` | `agl_rt_rand_int(low, high, out) -> i1` | `false` when `low > high`: emitter traps `Contract`, text `` `low <= high` is false; low = {low}, high = {high} `` (SM-15) |
| `float`, `bool` | `agl_rt_rand_float() -> double`, `agl_rt_rand_bool() -> i1` | direct |
| `bytes(count)`, `Rand.bytes` | `agl_rt_rand_bytes(out, count)` | writes a `Bytes` like `text_call` |
| `hex(n)`, `token(n)`, `uuid` | `agl_rt_rand_hex/token/uuid(out, n)` | writes a `Str`; ports of `url_base64` (RN-7) and `uuid` |
| `pick(items)` | `agl_rt_rand_index(len) -> i64` (−1 for empty, no draw, RN-4) | emitter reads the element, retains it, wraps `Option` |
| `shuffle(items)` | `agl_rt_rand_shuffle(list, elem_size)` on a fresh copy | Fisher–Yates from the end (RN-4); copy retains elements as `list` copies do |

`hex`/`token` take `Positive` and `bytes` takes `Natural`: the checker proves both at the call
(`contract-refinement-not-proved` otherwise), so no count reaching the extern is out of range; the
interpreter's `unchecked("Positive")` branch is unreachable from checked code and is not mirrored.

## Errors and recovery

No new diagnostics. Runtime trap: `Contract` (`int`), raised only where the checker could not rule
`low > high` out.
The interpreter's heap-limit `OutOfMemory` for large `bytes`/`hex`/`shuffle` is not mirrored:
BK-24 already rules it (no heap limit under `agl build`; a failed allocation prints
`agl: out of memory`, 101). The runtime sizes buffers with checked arithmetic (`hex` is 2n, `token`
⌈4n/3⌉), so a huge count reaches BK-24's path rather than overflowing a length.

## Spec gaps and choices

- G1: where the compiled `Rand` stream lives — its own runtime generator seeded from the case seed,
  apart from the scheduler's, one stream shared by every task (amends SIM-7, mirrors SD-2). Decision
  row, pinned by `run/0030-sim-rand-tasks`.
- G2: `rand.Secure` lowers as the `Io` token (BK-50's representation), parameters included.
  Decision row, pinned by `run/0030-sim-rand-tasks`.
- The real-`Io` refusal is BK-4 with AR-6, and heap limits are BK-24: no new rows.

## Conformance plan

- `run/0014-sim-rand-seeded` leaves `run/build-skip` (accepting).
- `run/0029-sim-secure-rand-all` (accepting): seed 7; `Rand.bytes`, every compiled `Secure` method,
  a full-span `int`, `bytes(0)`, pick and shuffle of an empty list; output pins the sequence.
- `run/1007-sim-rand-int-contract` (rejecting): `int(low: <drawn 0..9>, high: 6)` in a loop traps
  `Contract` at the same draw in both builds, 101.
- `run/0030-sim-rand-tasks` (accepting): seed 11, two tasks and `main` draw through a
  `rand.Secure` parameter; the trace is not empty, so a `Rand` drawn from the scheduler's stream
  would change both the numbers and the trace.
- `run/0031-sim-secure-rand-edges` (accepting): seed 0, so the first full-span-plus-one `int` draws
  again; `token` tails and alphabet; `pick`/`shuffle` over `List<Int>`, nested lists, records, one
  element, 50 shuffles in a loop; a `rand.Secure` returned from a function.
- `agl-run/1011`, `1014`, `1099` stay in `agl-run/build-skip` (rejecting under the real `Io`);
  `1014` gains a `build-stderr` pinning the refusal at `` `Secure.from` ``.
- `agl-run/0166-build-seeded-not-built` (rejecting, in `build-skip`): `rand.Seeded` stays refused,
  `build-stderr` pins `` `Seeded.from` ``.

## Review
- spec-reviewer (design, uncommitted note): fix-then-ship — 2 MAJOR (tasks case, `Secure` parameter lowering) and 3 MINOR fixed in the note and cases
- spec-reviewer (review, 5c4e8fa6): fix-then-ship — 2 MAJOR (redraw branch unpinned: ported unit test + `run/0031`; decision rows SIM-11, SIM-12 added), 3 MINOR fixed (`run/0031` pins `Secure` result, token tails, counted elements)
- rust-reviewer (review, 5c4e8fa6): ship — 3 MINOR fixed in the fix pass (length tests widened, `rand` route and doc dropped, counted-element case)
