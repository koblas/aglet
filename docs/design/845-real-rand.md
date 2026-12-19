# 845: Real randomness under the real `Io`

**Implements:** DOC-SPEC 12 (SplitMix64 and how draws map outputs to values), 13 `std.rand`
and the `Rand` capability ("Secure randomness from the operating system"). **Amends:** AR-6,
BK-50's refusal for `Rand`, SIM-11 and SIM-30 (their "refused under the real `Io`"). **Status:** built

## Scope

Under the real `Io` of `agl run` and `agl build`, `Rand.bytes`, `Secure.from` and every
`Secure` member, and `Seeded.from_entropy` read the operating system's entropy instead of
stopping with "not built yet". The simulated `Io` and `rand.Seeded` keep their exact output.
`Fs`, `Net`, `Proc`, stdin and `http` stay refused (#844, #846–#849).

## Design

One "output" of `Rand` is 64 bits. Simulated, it is the world's SplitMix64 next output, as
now. Real, it is 8 bytes from the operating system read little-endian, the same reading RN-2
gives `Seeded.from_entropy`. Everything above an output (int rejection, float's top 53 bits,
`bool`, `index`, Fisher–Yates `shuffle`, `bytes` dropping the rest of its last output, hex,
token, uuid) is shared code, so the value mapping cannot drift between the two sources.

- **Shared mapping.** In each crate the methods now on the SplitMix64 type move to a small
  trait whose one required method is `next(&mut self) -> u64`, with the mapping as default
  methods. SplitMix64 implements it unchanged; a host source implements it by reading 8 OS
  bytes. `rand.Seeded`, `t.forall` and the scheduler keep using SplitMix64 directly.
- **agl-interp.** `World.rand` becomes an enum: the simulated SplitMix64, or the host source.
  `World::real()` builds the host one, so every native routes with no per-call branch. The
  host source reads `/dev/urandom` through `std::fs::File` and `read_exact`, opened once at
  the first draw. Not `getrandom`/`arc4random_buf`: the workspace sets `unsafe_code =
  "forbid"` and agl-interp has no FFI; adding a crate is not worth it for an interpreter that
  runs on Linux and macOS only, where `/dev/urandom` is the kernel CSPRNG. `not_built_real`
  drops `CapKind::Rand`; a `Secure` is a `Value::Cap` of kind `Rand`, so all its members
  follow.
- **agl-rt.** `draw()` and `agl_rt_rand_next` branch on `crate::simulated()`: simulated, the
  seeded world stream as now; real, a stateless host source per call (no shared state, so no
  atomics to race). The host source calls `arc4random_buf` on macOS and `getrandom(buf, len,
  0)` on every other target (no default branch: macOS, else `getrandom`) in a fill loop that
  retries `EINTR` and short reads. Without this branch the
  real build would draw from SplitMix64 seeded with 0 (AR-11): a simulated stand-in (INV-11).
- **Tasks.** In the interpreter, the host variant travels with `World` between tasks; whatever
  `pack` leaves behind must not be a SplitMix64(0) that a task then draws from. agl-rt draws
  statelessly, so its tasks need nothing.
- **agl-llvm.** `rand_member` drops the `simulate.is_none()` refusal. The real `Rand` is
  already BK-50's `Io` token, so `Secure.from(r)` is `r` as in SIM-12.

## Errors and recovery

No new diagnostic. `Secure.int(low, high)` with `low > high` traps `Contract` as it does
simulated (SM-15). If the operating system gives no entropy (no `/dev/urandom`, a `getrandom`
error other than `EINTR`), the program stops with status 2 and
`agl: cannot read entropy from the operating system: <os error>` on stderr, the same in both
builds. Never a fallback to a seeded stream, never a panic. A case cannot make the OS fail, so
AR-26 is pinned by a unit test in each crate through a test seam (the interpreter's host source
opened on a missing path; agl-rt's fill loop given a failing read): status 2, the exact
message, no panic.

## Spec gaps

- **AR-25** (amends AR-6, BK-50's refusal for `Rand`): where the real `Rand` reads entropy, and
  what one output is. The OS (interp: `/dev/urandom`; build: `arc4random_buf` / `getrandom`);
  one output is 8 bytes little-endian, mapped as the simulated stream's outputs are. Known
  difference: on Linux before 5.6, `/dev/urandom` does not block before the pool is
  initialised, while `getrandom(.., 0)` does; accepted for the interpreter.
- SIM-11 and SIM-30 are amended: their "refused under the real `Io`" now reads as AR-25;
  their pins move from the deleted `1014-…` and `1205-…` to `0301-…` and `0302-…`.
- **AR-26**: no entropy from the OS stops the program with status 2 and a message; no fallback
  (INV-11).

## Conformance plan

Every case is in `agl-run`, runs under `agl run` and `agl build`, and prints properties, never
values. Each accepting case also checks a draw against the first output of SplitMix64 seeded
with 0, the stand-in a real `Rand` must never be (wrongly fails with probability 2^-64). Three
"not built" cases are removed with their `build-skip` lines; `1099` is retargeted:

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `agl-run/1099-build-fs-param-not-built` | rejects | was `1099-build-rand-param-not-built`; keeps BK-50's refusing half: an `Fs` parameter is refused at the member call, `build-stderr` pinned, still in `build-skip` |
| `agl-run/0300-real-rand-bytes` | accepts | replaces `1011-rand-not-built`: `io.rand.bytes(n)` lengths for 0, 1, 8, 9, 64; a `Rand` passed as a parameter; two `bytes(16)` differ |
| `agl-run/0301-real-secure-all` | accepts | replaces `1014-secure-rand-not-built`; the issue's example: uuid length 36 and shape (`-` at 8/13/18/23, `4` at 14, one of `89ab` at 19), lowercase hex; two uuids differ; `hex(n)` 2n long, `token(n)` lengths; 1000 `int(1, 6)` in range; `float` in `[0, 1)`; `bool`; `bytes` length; `pick` gives a member, `None` on empty; `shuffle` sorted equals the input |
| `agl-run/0302-real-seeded-entropy` | accepts | replaces `1205-build-seeded-entropy-real-io-not-built`: two `from_entropy` generators differ; a copy of one draws as the original does (Data) |
| `agl-run/0303-real-rand-tasks` | accepts | spawned tasks draw OS entropy too (not a seeded world left behind by `pack`); a `rand.Secure` parameter (SIM-12) |
| `agl-run/1255-real-secure-int-contract` | rejects | `Secure.int(5, 1)` under the real `Io` traps `Contract`, same status and stderr under both |

Simulated output unchanged: the existing `run/` and `test/` rand cases and the unit tests
`draws_match_the_interpreter`, `seeded_draws_match_the_interpreter` stay green unblessed.

Docs: `docs/toolchain/run.md` "Not built yet", `docs/toolchain/build.md`'s `Rand` example and
`docs/index.md`'s `agl run` row stop listing `Rand`.

## Seen, not filed

- `docs/index.md`'s `agl build` row still says "Not built yet (Phase 2); exits with status 2": predates this slice.

## Review

- spec-reviewer (design): fix-then-ship — 4 MAJOR fixed in the note (stand-in check, 1099 kept for BK-50, AR-26 unit-pinned, SIM-11/SIM-30 amended); MINOR tasks/Secure-parameter case added (0303); MINOR old-Linux `/dev/urandom` named in AR-25
- spec-reviewer (review, dc4eaf58): fix-then-ship — MAJOR (stand-in check not on the first draw in 0300/0301) fixed in the fix pass; MINOR EOF message differs between builds fixed (interp maps EOF to `EIO`); MINOR stale pins in AR-6/BK-50/SIM-11/SIM-30 not fixed: `docs/decisions.md` is add-only, and AR-25 records where those pins moved
- rust-reviewer (review, dc4eaf58): ship — MINOR one read per output fixed (buffered `/dev/urandom`); MINOR `host_next`'s `die(2)` wiring untested, left: it exits the process, its parts (`fill`, the message) are tested; MINOR duplicated `Draw` mapping deferred (#868)
