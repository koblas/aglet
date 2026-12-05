# 040: std.rand with Secure and Seeded

**Implements:** DOC-SPEC 8 (capability table, second-class values), 12 (simulation paragraph:
SplitMix64 and its draws), 13 (`std.rand` listing, `Rand`'s one method, "Randomness."), 16
item 25. **Issue:** #165. **Records:** SM-4, SM-15 (#161), SL-21, API-6. **Status:** built

## Scope

- `Rand` keeps one method, `bytes`. `Rand.int` and `Rand.float` (#164) go, in the checker's
  listing and as natives.
- `std.rand`, a closed module with two opaque types and no functions:
  - `rand.Secure`: `Secure.from(source: Rand)`; `hex`, `token`, `uuid`, `int`, `float`, `bool`,
    `bytes`, `pick`, `shuffle`, all `self`.
  - `rand.Seeded`: `Seeded.from(seed: Int)`, `Seeded.from_entropy(source: Rand)`; `int`, `float`,
    `bool`, `bytes`, `pick`, `shuffle`, `split`, all `mut self`.
- Checker: `rand.Secure` is second-class (E0440, E0441) and not `Data`; `rand.Seeded` is `Data`
  and not `Json`. The two are distinct types, so one where the other is expected is a type
  mismatch.
- Interpreter, under simulated io only: `Seeded` exact and repeatable; `Secure` and
  `from_entropy` draw from the test's seeded `Rand` stream.
- Migration: every case that called `Rand.int` or `Rand.float`.

Out of scope: the parser and `fmt` (#171 is changing them), real OS entropy (no real io runs
yet), `t.forall` generation of a `Seeded` (generators are step 6), purity checking (not built).

## Design

**Interface text.** New `crates/agl-check/std/rand.agli`, `module std.rand`, two `pub opaque
type` lines, and an `impl` block per type. Secure's block spells out every shared method with
`self` (the spec says "every method below except split"; the text lists them, as SL-18 did for
`Log`). Registered in `std_sigs::FILES` (run) and `std_lib::MODULES` (closed, types `Secure` and
`Seeded`, both opaque, no values). Both are bodiless, so they are sealed (SL-24): `seeded.hex()`
and `secure.split()` are missing-member errors with no new code. `io.agli`'s `impl Rand` keeps
`bytes` only.

**Second-class.** `capture::second_class` also answers yes for `Def::Std("rand", "Secure")`;
every E0440/E0441 path goes through it (`var`, list and tuple elements, type arguments, closure
results, captures). The written-type pass (`written_second_class`) matched unqualified names
only; it gains a qualified branch that lowers the path type in its scope and asks
`second_class`, so a field `rand.Secure`, `List<rand.Secure>` and `(rand.Secure, Int)` are
caught.

**Type paths.** `m.T.f(…)` for a std module's type was untyped (`Unknown`); the field-expression
walk now resolves `rand.Seeded` to `Owner::Std` and types the associated function from its
signature, as it does `Int.parse`. This also types `c.Str.of`. `what()` says "a value that holds a capability" for Secure.

**Data and Json.** `env::holds` treats `rand.Secure` as not `Data`, next to the std handles.
`rand.Seeded` joins `STD_NO_CODEC`: it is `Data` (so `==` works) but no other module may encode
or decode an opaque std type (DOC-SPEC 4), so `json.encode(g)` is E0253.

**Contracts.** `STD_CONTRACTS` moves from `Rand.int` to `rand.Seeded.int` and `rand.Secure.int`,
keyed by the name `head_name` prints, so `agl api` still lists `traps Contract` (`api/0009`).

**`reaches`.** `agl api` lists `Rand` for a parameter whose written type is `rand.Secure` (RN-9).

**Runtime.** `world::SplitMix64` keeps the generator. It gains `bool`, `index` (for `pick`) and
`shuffle` next to `int`, `float` and `bytes`, so every draw has one mapping. A Secure under
simulation draws from the world's generator, a Seeded from a generator rebuilt from its state. New value variants:
- `Value::Seeded(u64)`: the generator's state. `==` compares states; `string.debug` prints
  `rand.Seeded.from(<state as Int>)`, which rebuilds the same stream.
- A `Secure` is the `Rand` capability value itself (`Value::Cap` of kind `Rand`), cloned; its
  draws take `world.rand`'s next output per word.

Natives live in a new `natives/rand.rs`, keyed `Secure.*` and `Seeded.*`; a `mut self` native
writes the new state into `args[0]`.

## Errors and recovery

No new codes. E0440 and E0441 fire through the existing paths; a Secure stored in a written type
is reported once, at the type, as today. A removed `Rand` member is the existing closed-listing
error (SL-24). `Seeded.int`/`Secure.int` with `low > high` trap `Contract` (SM-15 reworded).

## Spec gaps

The spec fixes the generator, the int and float draws, "None when empty", lowercase hex and a
version 4 UUID (RFC 9562), and says results "match across implementations". The rest is open;
each row goes to `docs/decisions.md` and into one `ruling` issue.

1. **RN-1 seed.** `Seeded.from(seed)`: the state is the seed's 64-bit two's complement.
2. **RN-2 entropy.** `from_entropy(r)`: the seed is `r.bytes(8)` read little-endian, i.e. one
   output of the simulated stream.
3. **RN-3 bool.** `int(0, 1) == 1`: the low bit of one output. This also fixes how `t.forall`
   generators draw a `Bool` ("draw from it the same way").
4. **RN-4 pick, shuffle.** `pick` on an empty list draws nothing; else `items[int(0, n - 1)]`.
   `shuffle` is Fisher–Yates from the end: for `i` from `n - 1` down to 1, swap `i` with
   `int(0, i)`; 0 or 1 items draw nothing.
5. **RN-5 split.** The child's state is the parent's next output; the parent moves on by one.
6. **RN-6 whole outputs.** Every draw takes whole 64-bit outputs. Secure takes one output of
   `Rand` per word (8 bytes, little-endian), so under simulation it gives #164's numbers. `bytes(n)`
   takes `ceil(n / 8)` outputs and drops the rest of the last one, for `Rand`, Secure and Seeded
   alike; `hex`, `token` and `uuid` (16 bytes, two outputs) inherit this.
7. **RN-7 token.** URL-safe base64 (RFC 4648 section 5) without padding.
8. **RN-8 Seeded as Data.** `==` compares states; `string.debug` writes
   `rand.Seeded.from(<state as Int>)`, which rebuilds the same stream (as SM-5 writes the building
   call for `Duration`).
9. **RN-9 reaches.** A `rand.Secure` parameter adds `reaches Rand` to `agl api`. DOC-SPEC 4 says
   `reaches` lists "the section 8 capability types", and Secure is not one, but it holds `Rand`,
   `query reaches Rand` promises the functions that can reach it, and API-6 over-approximates
   (INV-11). The ruling asks whether to keep it; dropping it later is a `--diff` major change.
10. **RN-10 the rejection zone (spec defect).** DOC-SPEC 12 says "rejects outputs at or above the
    largest multiple of n below 2⁶⁴". Read literally, a span of 2⁶⁴ rejects every output and a
    power-of-two span rejects its top n. SM-4 (#161) builds `zone = 2⁶⁴ − 2⁶⁴ mod n`, which never
    rejects for a power of two; RN-3 depends on it. Asked in the ruling.

Not a gap: `hex(bytes: 0)` breaks `Positive`, which step 6 reports as E0700 at check time (#106);
until then the run ends as not built, as a bad `Natural` does.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0078-std-rand` | accepts | Secure as parameter, `let`, argument, named function result, closure parameter; Seeded in `var`, field, list, capture, `==`, `Option<rand.Seeded>`; `split`; both constructors; `Rand.bytes` |
| `check/1195-std-rand-second-class` | rejects | E0440: `var` of Secure, field `rand.Secure`, `List<rand.Secure>`, `Option<rand.Secure>`, `(rand.Secure, Int)`, `(s, 1)`, `Some(s)`, `[s]`, `task.channel<rand.Secure>`, closure returning Secure; E0441: closure capturing Secure |
| `check/1196-std-rand-members` | rejects | `int`, `float` on `Rand` (removed), `hex`, `token`, `uuid` on Seeded, `split` on Secure, `rand.Seeded.nope(…)` (E0199), Seeded or `Rand` passed for Secure, Secure for `Rand`, `Secure.from(io)` (E0200), `mut self` on a `let` Seeded (E0400), `json.encode(g)` (E0253) |
| `check/1197-std-rand-not-data` | rejects | Secure is not Data: `s == s` (E0250), `string.debug(s)`, `json.encode(s)` (E0440) |
| `test/0020-sim-rand` (migrated) | accepts | Secure over `t.io.rand` gives #164's numbers (RN-7); `Rand.bytes` |
| `test/0023-std-rand` | accepts | Seeded exact outputs from seeds 42 and -1 (RN-1), computed by a reference SplitMix64 outside the interpreter; copy repeats the stream; `split` (RN-5); `bool`, `pick`, `shuffle` (RN-3, RN-4); `from_entropy` (RN-2); a dropped partial word (RN-6); `hex`, `token`, `uuid` exact values (RN-7); `==` and `string.debug` (RN-8) |
| `test/1010-std-rand-failures` | rejects | `OutOfMemory` from `hex`, `token`, `bytes` and `shuffle` under a 16 MiB heap; `hex` of a `Positive` 0 stops as not built (#106) |
| `test/1008-sim-failures` (migrated) | rejects | `Seeded.int` and `Secure.int` with reversed bounds the checker cannot see trap `Contract`; a failing `t.equal` shows a Seeded as its seed |
| `api/0009-dispatch` (migrated) | accepts | `roll(r: Rand)` through `rand.Secure.from(r).int`: `reaches Rand`, `traps Contract` kept; `session_key(s: rand.Secure)`: `reaches Rand` (RN-9) |
| `check/0072-io-std-calls` (migrated) | accepts | `io.rand.bytes` |

## Review

- spec-reviewer (design): fix-then-ship — 5 MAJOR fixed in the note and cases before code review (RN-9 `reaches Rand`; RN-8 and RN-6 recorded and pinned; a not-Data case; tuple, written-tuple, written-option and channel cases); MINORs fixed (RN rows trimmed, `Positive` is E0700's, SM-4's zone in the ruling, non-literal reversed bounds, Seeded `token`/`uuid`, a closure taking Secure). The aliased-qualifier case was dropped: lowering resolves aliases like any qualifier, and building a clash needs a second module
- spec-reviewer (review, 77d5f40): fix-then-ship — 2 MAJOR fixed in the fix pass (E0199 for an unknown associated function on a closed std type, `rand.Seeded.nope(…)`; `reaches Rand` for a method of `impl I for rand.Secure`, whose receiver the api renderer now qualifies); MINOR interchangeability and `Secure.from(io)` cases added to `check/1196`; MINOR `Show`/`Ord` on the rand types and E0250's reason deferred (#180)
- rust-reviewer (review, 77d5f40): fix-then-ship — MAJOR `shuffle` copied the list without reserving, fixed; MAJOR test gaps fixed (`test/1010-std-rand-failures`: `OutOfMemory` from `hex`, `token`, both `bytes` and both `shuffle`, a `Positive` of 0; Secure `bytes`, `float` and empty `pick`/`shuffle` in `test/0023`; a generic owner in `check/1195`); MINORs fixed (`hex`/`token` reserve 5n, an out-of-range seed is an internal error, `pick`/`shuffle`/`bytes` share one body, one table of capability-holding std types in `std_lib`). `<` on Seeded stops as not built (#149, #180)
- Deferred: #178 (E0440 twice for `None` under a written `Option<Io>`, pre-existing), #180. Ruling: #177 (RN-1..RN-10)
