# 810: compile package newtypes with `agl build`

**Implements:** DOC-SPEC 4 (Newtype), DOC-SPEC 13 (Data: `==`, hashing, `string.debug`, `.value`), BK-4, BK-35. **Status:** built

## Scope

`agl build` compiles every program that declares a newtype (`type Id = new Int`), with the
output `agl run` prints: construction `Id(7)`, `.value`, the pattern `Id(n)` (in `let` and
nested in `match`), the constructor as a function value (BK-63), `==`/`!=`, hashing and order
through a hand-written `Ord`, `string.debug` (`Id(7)`), the value in a contract report,
methods and hand-written trait impls, release of a newtype that owns heap data, generic
newtypes (`Wrap<T> = new T`), newtypes over newtypes and over records, and the JSON codecs
(`agl-run/0225-build-json-newtype` leaves `build-skip`).

Not here: `Shape::Foreign` stays refused as today (BK-4).

## Design

A newtype is laid out and handled as a one-field record whose field is `value` (BK-82). It
stays `ValTy::Named`, so trait dispatch (a hand-written `Ord`, `Show`, `Add`) finds the
package impl, never the wrapped type's.

- `crates/agl-llvm`: one helper on the module, `record_names(&TypeInfo) -> Option<Cow<[String]>>`,
  `Some(names)` for `Shape::Record`, `Some(["value"])` for `Shape::Newtype`, `None` otherwise.
  The record-only sites route through it: `layout` (emit.rs ~649/663), `print` for the
  contract report (~1969/2005), `Expr::Field` (~2756), pattern `sub_pats` (~3725), the
  per-type helper (helper.rs ~502: equality, hashing, drop/release), `list.rs` ~398,
  `cap.rs` ~277. `fields()` already reads `field_tys[0]`, substituting type arguments as for
  generic records, so `Wrap<T>` needs nothing more.
- JSON: not routed through the record codecs (json.rs ~415/~1055). `Codec::Newtype` gets its
  own encode arm (`json_enc_body`, ~293-460) and decode arm (~900-1110): encode and decode the
  inner codec at field 0, adding no `/value` path segment; a newtype map key over `String`
  decodes through `jd_key` and the key's decoder the same way. `unbuilt_check` already walks
  the inner codec, so a newtype over an unbuilt refinement keeps BK-72's refusal. `Show`
  dispatch (emit.rs ~1843) keeps refusing a newtype without a `Show` impl; the checker
  rejects that program first anyway.
- Construction `Id(x)` is `Expr::Construct` with no variant, as for a record.

This is a shared API change in `crates/agl-llvm` that #814's session may use; the PR says so.

## Errors and recovery

No new diagnostic. A newtype whose wrapped type the backend refuses is refused with that
type's BK-4 message, as a record field is today; `json.decode` of a newtype over a `len`
refinement is refused as BK-72 says (`agl-run/0264-build-json-decode-newtype-len-not-built`).

## Spec gaps

- **BK-82** — layout of a newtype under `agl build`. The spec says only that it is a distinct
  type with `.value`. Chosen: the one-field record layout above. Memory is the same as the
  wrapped value's; it keeps package dispatch and `string.debug` (`Id(7)`) for free.
  Generic newtypes are not a gap (DOC-SPEC 4: generic code is monomorphized); they build as
  generic records do (`agl-run/0261`, `0262`). One row, BK-82.

## Conformance plan

Expected files come from `agl run`; the cases are red under `agl build` until built.

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `agl-run/0260-build-newtype-core` | accepts | construct, `.value`, `let Id(n)`, `Some(Id(v))`, `[..].map(Id)`, `==`/`!=` over Int/String/List newtypes, record field, `Set` and sort through a hand-written `Ord`, release (BK-82) |
| `agl-run/0261-build-newtype-generic-nested` | accepts | `Wrap<T>` over Int/String/List, newtype over newtype and over a record, methods, hand-written `Show` (BK-82) |
| `agl-run/0262-build-newtype-place-match-recursive` | accepts | `t.value.push`, `c.value = …`, refutable `Id(0)` pattern, recursive `Nest = new Option<Nest>` (boxed field), `[1, 2].map(Wrap)` |
| `agl-run/0263-build-newtype-json-encode` | accepts | encode a newtype, a record of newtypes, `Map<Key, Int>` as an object (JS-10); decode an object map and a path error through a newtype field |
| `agl-run/0264-build-json-decode-newtype-len-not-built` | rejects (build refusal) | `json.decode` of a newtype over a `len` refinement stays refused (BK-4, BK-72) |
| `agl-run/0265-build-json-decode-newtype-value-not-built` | rejects (build refusal) | the same as a std function value (BK-63, BK-72) |
| `agl-run/0225-build-json-newtype` | accepts | JSON codecs over newtypes; leaves `build-skip` |
| `agl-run/1225-build-newtype-contract` | rejects (trap) | a failed `requires` reports `i = Id(100)` as `agl run` does |
| `agl-run/1226-build-newtype-method-trap` | rejects (trap) | overflow in a newtype method: same trace as `agl run` |

## Seen, not filed

- The checker accepts a write `c.value = 2` while DOC-SPEC 4 says a newtype is "read with `.value`"; MB-12 makes `.value` a field. Spec question, not a backend bug; `agl build` follows `agl run` (0262).

## Review

- spec-reviewer (design, e31593c9): fix-then-ship — 4 MAJOR fixed in the note and cases 0262-0264, MINOR 1-3 fixed (BK-83 folded into BK-82, 0263, `map(Wrap)` in 0262)
- spec-reviewer (review, 1d733c73): fix-then-ship — 2 MAJOR fixed (BK-82 amends BK-63; Int-range check through a newtype pinned in 0263), MINOR fixed (`Add` in 0260, 0265, generic and record newtype JSON in 0263, stale case comments)
- rust-reviewer (review, 1d733c73): ship — MINOR 3 fixed (0263); MINOR 1 (unreachable refusal in the contract-report arm) and MINOR 2 (untested malformed-IR guards in json.rs) kept as refusal-over-miscompile guards, no cost
