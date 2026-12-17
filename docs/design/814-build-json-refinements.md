# 814: `agl build` decodes JSON into `len`, `Float` and `matching` refinements

**Implements:** DOC-SPEC 13 "Time and JSON" (JSON table: "`decode` checks the refinement"), DOC-SPEC 12 refinements (`len`, `Float in`, `matching`), DOC-SPEC 4 float order. **Decisions:** BK-4, BK-70, BK-72, JS-10, JS-13, IV-8h. **Status:** built

## Scope

`json.decode` over a `Codec::Refine` whose check is `Len`, `Float` or `Matching` builds, directly and as a std function value (BK-63), anywhere a codec reaches it: top level, record field, list item, option, map key and value. The built program prints what `agl run` prints, message and path included. `unbuilt_check` and its refusal go away: after this slice every `Refine` check decodes.

Left out:
- `Expr::RefineOf` (`.of`) over non-`Int` checks stays refused ("a refinement's `of`"). The runtime check helpers below take plain values so `.of` can call them later.
- Newtype over a refinement stays on `build-skip` (`0225-build-json-newtype`): package newtypes are #810's.

## Design

What `agl run` does (`agl-interp` `natives/json.rs:671`): decode the base, then if `refine_holds(check, v)` fails, the error is `"{shown} is not a {name}"`, no path segment added, `shown = debug_within(v, 60)` or `"the value"`. The build mirrors it per check, after the base decode succeeds, in `emit/json.rs` next to the `Int` arm:

- **`Float { low, high, high_inclusive }`** on `ValTy::Float(w)`. Widen `Float32` to `f64` and compare against the `f64` bounds unrounded (the interpreter holds every float as `f64`): `Float32 in 0.0..=0.1` rejects a decoded `0.1`, whose `f32` value is above `0.1`. New `agl_rt_jd_refine_float(err, f64 v, i32 is32, i32 has_lo, f64 lo, i32 has_hi, f64 hi, i32 hi_incl, name, len) -> i1`. Order is `float_cmp`'s: NaN equals NaN and sorts above everything, `-0.0 == 0.0`. So NaN passes only with no upper bound; otherwise `lo <= v` and `v < hi` / `v <= hi` in ordinary IEEE compares (bounds are never NaN). The value text is `float_debug(v, is32)` (`agl-rt` `float.rs`, which already mirrors the interpreter: `math.nan`, `math.inf`, `1.0e300`), under the 60-byte rule below.
- **`Len { low, high }`** on `String`, `Bytes`, `List`, and `Map` and `Set`, which the checker also accepts and `refine_holds` counts (`eval.rs:2735`). The count is scalars for `String` (new rt helper over UTF-8), bytes for `Bytes`, items for the rest. Bounds are compared as `i128` clamped to `i64` the way the `Int` arm clamps.
- **The value text** (every check). `debug_within(v, 60)` tests its cap before each piece and once more after the last (`value.rs:820`, "The last piece may cross the cap too"), so it gives the whole `string.debug` text when that is at most 60 bytes, else `None`, shown as `the value`. The build renders the whole text and applies the same test: `String` through `quote_pieces` (`agl-rt` `lib.rs:1095`, the interpreter's `quote`), `Bytes` as `bytes.from_hex("…")`, `Float` through `float_debug`, `List`, `Map` and `Set` through the backend's existing `string.debug` printer for the type. Checked under `agl run` at 60 and 61 bytes (String, List) and 60 and 62 (Bytes, whose text has even length) in 0270. A failing `List`, `Map` or `Set` of 21 items or more is not rendered: its text is at least 3 bytes an item (each item at least 1, joined by `", "` inside `[…]`; `Map.from` and `Set.from` add more), so over 60, and the decode writes `the value` directly; the printer, quadratic in the items, runs only on 20 items or fewer. 0270 pins 20 one-digit items (exactly 60 bytes, shown) and 21 (the value) on a `List`, and 21 on a `Map` and a `Set`. A short collection of huge items, and a huge `String` or `Bytes`, are still rendered whole before the test; output is the same as `agl run`.
- **`Matching { patterns, low, high }`** on `String`. Length (scalars) first, as `holds_str` does, then every pattern in order; any miss fails with the value text below. A refinement of a refinement (`Ace = Sku matching "A.*"`) is two codecs: the inner check runs first and names the inner type (`"A-12" is not a Sku`).
  - New `agl-ir` API: `Pattern::nfa(&self) -> Nfa` (public, read-only), `Nfa { insts: Vec<NfaInst>, classes: Vec<NfaClass> }` with `NfaInst::{Char(char), Any, Class(u32), Split(i32, i32), Jmp(i32), Match}` and `NfaClass { negated, ranges: Vec<(char, char)> }`. The private `Inst`/`Class` stay as they are; `nfa()` copies them out.
  - The backend flattens one `Nfa` into a static `[i32]` table via `self.m.bytes` (as `jconst` does): header (inst count, class count), insts as `(op, a, b)` triples, then per class `(negated, n, lo0, hi0, …)`. One table per pattern, cached by pattern source so a pattern used twice is emitted once.
  - New `agl_rt_pattern_match(table, text ptr, len) -> i1` in a new `agl-rt` module `pattern.rs`: the same Thompson simulation as `Pattern::run` (two state lists and a `seen` stamp array, epsilon closure by explicit work stack), over scalars decoded from UTF-8, scratch from `agl_rt_alloc`. Linear in `insts × scalars`, as `agl run`.
- **Paths.** Map keys already decode through their codec and get `Seg::Key` on failure in the built decoder (0226 pins `[/abcd]`); records and lists add their segments as today. The refinement adds none.
- All messages go through `jerr(e).msg` like `agl_rt_jd_refine_int`. Value text is built into a runtime `Buf`, then `" is not a "`, then the name.

`unbuilt_check` and its one call at `json_read` (`emit/json.rs:567`) are deleted; the `_ => refuse` arm stays for value-type shapes the checker cannot produce.

## Errors and recovery

No diagnostic is added. The BK-72 refusal disappears. A decode failure is a `json.Error` value, as under `agl run`.

## Spec gaps

- **BK-85** (amends BK-72). Every refinement check decodes under `agl build`; the message's value text is the whole `string.debug` text when that is at most 60 bytes, else `the value`, as `agl run`'s `debug_within(v, 60)` gives; the build renders the whole text, then tests its length. Pinned by `0270`, `0271`.
- **BK-86**. A `matching` pattern runs in built code as a table of the checker's compiled NFA, interpreted by `agl-rt`, not as generated code; same instructions, same linear bound as `agl run`. Pinned by `0272`.

## Conformance plan

All `agl-run`, run by both suites; expected output blessed from `agl run`.

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `0226-build-json-refined-text` | accepts | off `build-skip`: `len` String, `Float`, refined map key paths |
| `0228-build-json-decode-len-refine-not-built` | accepts | off `build-skip`, `build-stderr` deleted; renamed `0228-build-json-decode-len-refine` |
| `0229-build-json-decode-value-not-built` | accepts | same, as a std value; renamed `0229-build-json-decode-value` |
| `0270-build-json-len-refine` | accepts | `len` on String (multibyte scalars count one), Bytes, List; open bounds; `len` on Map and Set; value text at the 60-byte edge for String (escapes counted), Bytes and List; nested record field and list item paths |
| `0271-build-json-float-refine` | accepts | `..`, `..=`, `..<`, low-only (NaN passes), high-only, `-0.0` at a `0.0` bound, `Float32` (incl. a bound `f32` rounding crosses), `math.inf`, `1.0e300` message, refined pairs-form map key and `Set` item paths |
| `0272-build-json-matching-refine` | accepts | whole-text only, classes, `\|`, `{m,n}`, two chained patterns, `matching` with `len`, scalars not bytes, empty pattern, the pathological linear pattern, refined map key |
| `1235-build-json-refine-fails-main` | rejects | a `matching` decode failure returned from `main`: status 1, error report |
| `1236-build-json-float-refine-fails-main` | rejects | a `Float` range decode failure returned from `main` |

## Seen, not filed

- The checker accepts `len` on `Map` and `Set`, which DOC-SPEC 12 does not list (IV-9 makes `len` on an unlisted type E0700). The build follows `agl run`.

- `.of` over a `len`, `Float` or `matching` refinement is refused by `agl build` (`emit.rs:2571`); the helpers here make it cheap. Below the bar: `agl build` refuses (BK-4) rather than miscompiles.
- The checker proves a `Float32` literal against an unrounded `Float in` bound (`let t: Tenth = 0.1` with `Tenth = Float32 in 0.0..=0.1`) while `.of` and decode reject it: ruling #818.

## Review

- spec-reviewer (design): fix-then-ship — 2 MAJOR (Map/Set `len`, `Float32` rounding pin) and 3 MINOR fixed in the note and cases; 1 out-of-slice MAJOR (Float32 literal proof) to ruling #818
- spec-reviewer (review, f429bd12): ship — 2 MINOR fixed in c04a1a40 (std-value rows in 0229; BK-72 superseded by BK-85, row left as is since the log is add-only)
- rust-reviewer (review, f429bd12): fix-then-ship — 1 MAJOR (quadratic print of a long failing collection) and 3 MINOR fixed in c04a1a40; nested large items deferred (#821)
