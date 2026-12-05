# 038: `std.json` in `agl test`

**Implements:** DOC-SPEC 13 ("Time and JSON", its mapping table; "Text formats": compact JSON,
fields in declaration order; "Compiler-provided operations"; the `std.bytes` listing's
`to_base64` comment), DOC-SPEC 4 ("The unit type": `()` is an empty array; "`std.json` writes
every numeric type as a number"), DOC-SPEC 6 ("Type arguments": `json.decode<Order>(text)`),
DOC-SPEC 9 (decode failures are values, not traps). Builds on 034 (instances, `OrdBy`,
`TypeArgs`), 035 (limits) and 037 (std bodies at run time). **Pitfalls:** W-10. **Issues:**
#158, part of #156; ruled in #166 (DOC-SPEC rev 360); W-10 deferred to #167. **Status:** built

## Scope

| Built | Not built (where) |
| --- | --- |
| `json.parse`, `json.encode<T>`, `json.decode<T>`, as calls and as function values | `http.text`, `http.send`, `get`, `serve`, `testing.host` (#159) |
| `http.json(status, value)`: the `Response` it builds | Codecs of std types whose body the checker does not type: generic ones, and `Trap` (#168) |
| Every row of the mapping table, every prelude Data type, std records and sums with bodies | |

## Design

**A codec per concrete type, made by lowering.** A value alone cannot be decoded, and cannot
always be encoded (an empty `Map<String, Int>` is `{}`, an empty `Map<Int, Int>` is `[]`). So
lowering turns the call's `T` into a codec tree, the way design 034 turns a key type into an
`OrdBy`. `agl-ir` gains:

```rust
pub type CodecId = u32;               // index into Program::codecs
pub enum Codec {
    Unit, Bool, Int(IntTy), Float(FloatTy), Str, Bytes, Instant, Duration,
    List(CodecId),
    Set { item: CodecId, ord: OrdBy },
    Map { key: CodecId, value: CodecId, ord: OrdBy, object: bool },
    Tuple(Vec<CodecId>),
    Option { some: CodecId, wrap: bool },          // wrap: JS-2
    Record { ty: TypeId, targs: TypeArgs, fields: Vec<CodecId> },
    Newtype { ty: TypeId, targs: TypeArgs, inner: CodecId },
    Sum { ty: TypeId, targs: TypeArgs, variants: Vec<Vec<CodecId>> },
    Refine { name: String, base: CodecId, check: Refine },
    Unsupported(String),                           // fails the call, naming the issue
}
```

Field and variant names are read from `Program::types[ty]`, so a variant is found by name, never
by a fixed index. `Expr::Std`, `Expr::StdFunc` and `Callable::Std` gain `codec: Option<CodecId>`
beside `ord`; eval saves and restores `Interp::codec` around the native as it does `ord`. So the
natives table still serves `json.*` and `http.json`, and `std_natives` stays two-way.

**Lowering (`agl-check/src/lower/codec.rs`).** For `json.encode`, `json.decode` and `http.json`,
`T` comes from `facts.targs[callee]` through the instance map, as `std_ord` reads its key.
`Mono` interns codecs by concrete `Ty`. A nominal type reserves its id before its parts are
lowered, so `Tree` refers to itself and the walk ends. Polymorphic recursion is cut by DI-3's
style of bound: past 4,096 codecs, or a type past `MAX_TYPE_DEPTH`, the node is `Unsupported`.

- Records, newtypes and sums: `env.fields` and `pkg_ctor` with the type arguments substituted;
  `TypeArgs` from `mono::type_args`, so a decoded `Box<Int>` equals a built one.
- Refinements: `ids.refines` and the prelude's `Natural`, `Positive`, `Byte`. One whose check
  is not built is `Unsupported` (#106), never an unchecked accept.
- `Set` and `Map` carry their own `OrdBy` from `mono::resolve(Ord, cmp, key)`; decode sets
  `Interp::ord` per node.
- Prelude sums (`Result`, `Ordering`, `Timed`, `TrapKind`, `Cancelled`) through `prelude_ctor`.
- Std records and sums: `StdSigs` now also lowers each non-generic std body's field types with
  its own type lowering, so the `.agli` text stays the one source (a narrowing of SL-19: the
  types are used only for codecs). `json.Value`, `json.Error`, `http.Response`, `fs.Entry`,
  `env.Platform`, `proc.Output` and the std error sums get codecs this way.

**Text (`agl-interp/src/jsontext.rs`, from the #156 draft).** An iterative reader to a small
tree whose numbers keep their text, so `Int` never passes through `Float`; nesting past
`MAX_DEPTH` = 1,000 is an error. The draft's `hex4` accepted `\u+0e9` and now checks four
ASCII hex digits. Line and column come from the byte offset only when an error is made.

**Codec run (`agl-interp/src/natives/json.rs`).** `encode` writes straight from the `Value`
with a work stack, no tree and no host recursion. `decode` walks the text tree with the codec,
at most `MAX_DEPTH` deep. Each object's members are indexed once by key (duplicates are found
there). The path is built only when an error is made, from a stack of segments. Growth is
charged with `reserve` and `room_for_one`, as `coll` does.

## Errors and recovery

No diagnostics. A failed `decode` or `parse` is `Err(json.Error(message:, path:))`; nothing
traps. `encode` cannot fail. A codec node that is `Unsupported` fails the test as not built
when the call runs, naming its issue, as other not-built nodes do.

## Spec gaps

Settled by the spec, cited in the cases: `Int` is written in full (the table); base64 is the
standard alphabet, padded (`to_base64`'s comment, decoded strictly as SR-11 does); `()` is `[]`
(DOC-SPEC 4); records write fields in declaration order (Text formats).

Open or in conflict, in ruling order (decisions JS-1 to JS-15; ruling asked in #166):

1. **JS-13 Opaque types and refinements against E0197.** DOC-SPEC 13 gives every Data type a
   codec, but DOC-SPEC 3 lets only the home module make values of an opaque type, so
   `json.decode<shop.Cents>("{\"amount\":-5}")` would forge one its smart constructor forbids
   and put private field names on the wire (INV-11). Until ruled, the codec of a package opaque
   type is not built. A refinement decodes through its check, as `.of` does.
2. **JS-1 `json.Value` is a sum, so it encodes tagged** (`{"tag":"Number","value":1.0}`), and
   `decode<json.Value>` reads that form, not raw JSON. The table says so; it is probably not
   what was meant. `parse` is the raw reader.
3. **JS-14 Error unions** have no table row, and two members can share a variant name
   (`A.Gone(id:)`, `other.B.Gone(id:)`), so a tag cannot tell them apart. Until ruled, the codec
   of an error union is not built.
4. **JS-4 NaN and the infinities (a spec defect).** DOC-SPEC 4 says every numeric type is
   written as a number, which JSON cannot do for these. Built: the strings `"NaN"`,
   `"Infinity"`, `"-Infinity"` (proto3's JSON mapping), which `decode<Float>` reads back
   (exact case). `encode` has no error channel and bare `NaN` is not JSON.
5. **JS-2 `Option<Option<T>>` (two passages in conflict).** The table says `null` or the value,
   so `Some(None)` and `None` both write `null`; DOC-SPEC 4 writes `()` as `[]` precisely so
   `Some(())` and `None` stay distinct. Built: an `Option` whose payload can itself write
   `null` (an `Option`, or a newtype or refinement over one) writes `Some(x)` as `[x]`:
   `None` → `null`, `Some(None)` → `[null]`, `Some(Some(1))` → `[1]`. If JS-1 flips to raw
   JSON, `json.Value` joins that set.
6. **JS-3 A variant field named `tag`** collides with the tag. The codec of such a sum is not
   built. A record field named `tag` is fine.
7. **JS-10 `Map` keys.** As the table says: `Map<String, V>` is an object; any other key type,
   a refinement or newtype of `String` included, is an array of `[key, value]` pairs.
8. **JS-5 Duplicates.** `decode` and `parse` reject a key twice in one object, an item twice in a
   `Set`, and a key twice in a `Map` written as pairs (equal under the key's order).
9. **JS-6 Unknown object members** are ignored by `decode`. Otherwise `decode` takes only the
   shapes `encode` writes, up to member order, whitespace, string escapes, number spelling
   (JS-7) and the RFC 3339 forms `parse_rfc3339` takes (JS-12).
10. **JS-7 Numbers.** `decode<Int>` (and every integer type) takes a number whose exact decimal
    value is a whole number in range: `100`, `1e2`, `100.0`, `-0`; never `1.5`. It is computed
    from the text with a bounded exponent. `decode<Float>` takes any number; one that rounds to
    an infinity is an error, as it is for `parse`. `Float32` is parsed as `f32` directly.
    `encode` writes floats with `Show`'s text, which is valid JSON (`1.0e-7`).
11. **JS-8 `json.Error`.** `path` is an RFC 6901 JSON Pointer (`""`, `/sizes/1`). Messages:
    `expected a string, found a number`, `missing field "pct"` (path of the object),
    `200 is not a Pct`, `unknown tag "Nope"`, `duplicate key "a"`. A syntax error has path `""`
    and a message ending `at line L, column C` (columns count scalars).
12. **JS-9 Depth.** Text nested over 1,000 levels is an error. `encode` writes any depth, so
    `decode(encode(x))` fails for a value nested deeper.
13. **JS-11 `http.json`** builds `Response(status:, headers: [("content-type",
    "application/json")], body:)`, the body the UTF-8 bytes of `encode(value)`.
14. **JS-12 `Instant` and `Duration`.** `Instant` is SM-3's `to_rfc3339` text and reads any text
    `parse_rfc3339` takes; `Duration` is an integer of nanoseconds within `Int`.
15. **JS-15 Codec bound.** Past 4,096 codecs, or for a type past DI-3's size bound (a type whose
    codec does not close), the node is not built.

A codec node that is not built fails the call before it reads or writes anything, whichever
value is passed. Std bodies typed for codecs narrow SL-19, whose row is updated. W-10 (a
wire-format section in `api.agli`) is out of scope; it is deferred to #167.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `test/0022-json` | accepts | every table row both ways: records in order, missing `Option` field, unknown member ignored, sums with tag (generic and recursive), newtype, refinement, `List`, `Set`, tuple, both `Map` forms (empty too), `Option`, `()`, `Int` in full, every int width and `Float32`, `Bytes`, `Instant`, `Duration`, `json.Value` tagged, `json.parse`, string escapes and surrogates, `1e2` as `Int`, NaN strings, `Option<Option<Int>>`, a `Set` keyed by a package `cmp`, `encode` as a function value, `http.json`'s `Response` |
| `test/1009-json-failures` | rejects | each `json.Error` shown by a failing `t.equal`: wrong kind, refinement out of range (`Int in`, `String len`), bad list item path, missing field, missing tag, fraction for `Int`, `Int8` and `UInt8` out of range, `Int` past its range, huge exponent, `"1e400"` for `Float`, `1e39` for `Float32`, `"nan"`, a non-special string for `Float`, tuple length, `()` given `[1]` and `null`, `Option<Option<Int>>` given `[]` and `[1,2]`, a `Map<String, Int>` given an array and a `Map<Int, Int>` given an object, a malformed pair, bad base64, bad RFC 3339, fractional `Duration`, unknown tag, `decode<json.Value>("1")`, duplicate key, `Set` item and pair key, duplicate key in `parse`, depth over 1,000, `\u+0e9`, bad and trailing text; an error returned with `?`; not built: a variant field named `tag`, a package opaque type, an error union |
| unit tests | | reader and writer, exact integer text, codec interning of a recursive and a polymorphically recursive type |

Peak memory is measured per case with `/usr/bin/time -l` and must stay under about 150 MB.

## Ruling (#166, DOC-SPEC rev 360)

The user ruled every item; the rows in `docs/decisions.md` now cite rev 360. What changed from
the list above:

- **JS-13, JS-14.** The checker owns them. `Json` is a prelude marker interface the compiler
  implements, extending `Data`, for the `Data` types that hold no error union and no opaque type of
  another module (`time.Instant`, `time.Duration` have codecs; `c.Str` has none). It is decided
  where the bound is checked (`Env::implements_in`, `Leaf::NotJson { home }`), so a home module may
  encode its own opaque type. `json.encode`, `json.decode` and `http.json` take `T: Json`; a type
  argument that fails is E0253 where it is supplied, never in an instantiated body; `impl Json` is
  E0230. The run-time not-built codecs for both are gone; an error union reaching lowering is an
  internal error.
- **JS-3.** E0252 at the declaration of any sum with a variant field named `tag`
  (`items::tag_field`); the codec no longer checks.
- **JS-1.** `Codec::Value`: `json.Value` is the raw JSON it describes; decode reuses `parse`'s
  conversion. **JS-2** now counts `json.Value` as nullable.
- **JS-10.** A key whose underlying type is `String` gives an object; encode reads the key's text
  through its newtypes, decode runs the key's codec on each member name.
- **JS-16 (new, open).** A special float inside a `json.Value` is written as a string, as `Float`'s
  is, and so reads back as `Text`.

Cases: `check/0077-json-bound` (accepting) and `check/1194-json-codecs` (rejecting) for `Json`,
E0252 and E0253, through generic functions too; `0022-json` and `1009-json-failures` updated.

## Review

- spec-reviewer (design): fix-then-ship. Five MAJORs, folded in before code:
  - opaque types against E0197: not built until ruled (JS-13, ruling item 1);
  - error unions have no row: not built until ruled (JS-14);
  - JS-4 framed as a defect in DOC-SPEC 4, JS-2 as two passages in conflict, with its JS-1 link;
  - rejecting cases added for `()`, nested options, both `Map` forms, `UInt8`, `Float32`,
    `"nan"`, `decode<json.Value>`, `String len` and a `matching` refinement.

  MINORs folded in: JS-10 follows the table literally (only `String` gives an object), JS-6
  states every leniency, the codec bound is JS-15, SL-19 is updated, W-10 deferred (#167).
- spec-reviewer (review, 6e4d0ba): fix-then-ship. One MAJOR fixed in the fix pass: JS-6 now
  names the any-order `Set` and `Map` leniency and the refused lone surrogate and BOM, each
  pinned. MINORs fixed: cases pin JS-2's newtype, JS-3's record `tag` field, JS-7 for `parse`,
  JS-12's `Duration` bound, JS-9 past 1,000 levels and the refinement rejections; JS-8 names the
  pair-key duplicate. MINOR deferred: the `Trap` codec (#168), pinned by `a_trap`.
- rust-reviewer (review, 6e4d0ba): fix-then-ship. One MAJOR fixed: `decode` and `parse` reserve
  the tree their text may need before reading, pinned by `text_past_the_heap`. MINORs fixed: the
  encode work stack is charged, number text is shortened in messages, the not-built check moved
  from every call into lowering, the doubled growth helper and extra clones are gone, the codec
  bound is documented as per package, and `deep_nesting` pins 980 levels.
- spec-reviewer (round 2, rev 360 ruling, 6d3a52c): fix-then-ship. Two MAJORs fixed: an
  `impl`'s `T: Json` bound now holds for an opaque type in its home module (`Env::json_home`,
  pinned in `check/0077-json-bound` and `check/1194-json-codecs`); a duplicate object member under
  a key's `Ord` gets the member's path (`a_duplicate_member_under_the_key_order`).
- rust-reviewer (round 2, 6d3a52c): ship. No finding in the diff. A checker hang that does not
  need this code (a type that grows its argument two ways) is deferred to #170.
