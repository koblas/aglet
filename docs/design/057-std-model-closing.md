# 057: Closing the modelled prelude types, std type-argument bounds, integer constants

**Implements:** DOC-SPEC 4 (the `Map`/`Set` key rule, "Every integer type T"), 5 (member
lookup), 6 (bounds on type arguments, E0240), 13 (the std listings). **Issues:** #100 (STD-4),
#193 (SEL-1b), #45 (GN-17), #186 (SL-D1), #98 (STD-2). **Status:** built

## Scope

- **#100, #193.** A primitive (`Int` … `Float32`, `Bool`, `String`, `Bytes`) and a prelude type
  whose members section 11 or 13 lists (`List`, `Map`, `Set`, `Option`, `Result`, `Seq`,
  `Task`, `Sender`, `Receiver`, the capabilities) is closed: a member found nowhere is E0199,
  through a value (`xs.lenght()`, `rx.nope(io)`) and through a type path (`Int.nope`,
  `List.nope()`). A built-in interface method used as a value (`x.show`) or through its type
  (`Int.show(x)`, with MB-8's fix) gets the method advice. A refinement of one (`Natural`, a package `type Small = Int in 0..=9`) is closed
  through its base when reached through a value; a type path through a refinement stays open
  (SL-9, #263). Members still found: the listing, the built-in `show`/`cmp`/`add`/`sub`/`mul`
  where the type implements the interface, `find_cause`, and a package's `impl I for Int` or
  blanket `impl<T: …> I for T` (`impls_for` already indexes `ImplKey::Prim` and
  `ImplKey::Named`; probed). A package type that shadows a prelude name and was dropped by E0196
  is no longer read as the prelude type in a path, so `Seq.range(3)` after `type Seq` is the
  E0196 alone.
- **#45, #186.** A written std type's arguments are checked against its declaration's bounds,
  as a package type's are: `stream.Reader<Int>` is E0240 (`S: stream.Source`). `Map<K, V>`
  needs `K: Ord` and `Set<T>` needs `T: Ord` (DOC-SPEC 4's table); the prelude has no
  declaration for them, so a two-row table beside `PRELUDE_ARITY` holds the bound. The
  argument counts of std and prelude types are already checked (E0200); this slice pins them.
- **#98.** `T.min_value` and `T.max_value` for each integer type (`Int`, `Int8` … `UInt64`) are
  constants of type `T`, typed from `Prim::int_range`, kept in their own table (not std
  members, so the interpreter's natives listing does not grow), and lowered straight to an
  integer literal. They evaluate in constant initializers and tests.

**One PR.** These five share two mechanisms (closing member lookup, checking written type
arguments) and one small table; together they are a few hundred lines and one reviewable PR.
The other four issues of the batch each need a mechanism of their own (typed std bodies, an
effect/purity predicate, std `Show`), so they do not fit.

**Left open, each to its own slice (commented on the issue):** #149 (std type bodies), #99
(purity of function arguments), #162 and #180 (`Show`/`Ord` on std types, E0250's reason).
Prelude types with no listing stay open: `Ordering` (its `reverse`, used in DOC-SPEC 6's law,
is not listed in section 13), `Trap`, `TrapKind`, `Cancelled`, `Timed`; and a std record or sum
with fields stays open until #149.

## Design

- `Env::closed` (`types/env.rs`): `Ty::Prim(_)` is closed; `Def::Prelude(n)` is closed when it is
  a capability or a listing owner (`Owner::of` is `Some`). Callers that restrict to package
  types are unchanged.
- `no_member` (`infer/member.rs`): judges a refinement by its base as well as itself.
- `std_type_member`: E0199 whenever the owner's type is closed (was: std types only); the
  integer constants are looked up before the listing. A new fact `int_consts: HashMap<u32,
  (i128, Prim)>` records each, and `lower/body.rs` turns it into `Expr::Int`.
- `prelude_type_path`: also `None` for a name in the module's `dropped` set.
- `kinds.rs` `written` / `args_meet_bounds`: besides `Def::Pkg`, a `Def::Std` type's parameters
  come from `StdSigs::type_params` with their bounds from `Env::bounds`, and `Map`/`Set` from
  the new table. The message is the package one (`` `Reader`'s parameter `S` needs ``).

## Errors and recovery

- E0199 for an unknown member of a closed prelude type; the result is `Unknown`, so a
  comparison or a `select` arm on it adds nothing (`xs.lenght() == 0` is one E0199; `_ =
  rx.nope(io) => 0` is E0199 with no E0620, since SEL-2 already skips an arm of unknown type
  that has a diagnostic).
- MB-6's idioms (`xs.length()` → E0…) still win over E0199, as for package types.
- E0240 at a written argument; a `let m: Map<Thing, Int> = Map.from(ps)` is one E0240 at the
  written type and one at the call, as for a package `Box<T: Ord>` and `mk<T: Ord>` (probed):
  two sites, each its own fix.

## Spec gaps

| Id | Question | Reading |
| --- | --- | --- |
| SB-1 | Which prelude types are closed | Those with a listing, and the primitives. `Ordering`, `Trap`, `TrapKind`, `Cancelled`, `Timed` stay open: section 13 lists none of their members, and DOC-SPEC 6 uses `Ordering.reverse` (`Ordering` closed since ruling #262, below) |
| SB-2 | Where `T.min_value`/`max_value` live | A Rust table typed from each integer type's range, not interface text: the notation has no associated-constant line. Only the integer types (not `Natural`, `Float`, a package refinement) |
| SB-3 | The bound on a written `Map`/`Set` | `K: Ord` / `T: Ord` (DOC-SPEC 4's table; T-23 gives `Bool`, tuples and `Option` none), checked like a declared bound. Supersedes the part of SL-4 that left it open; `Map.from`'s own bound stays. A second-class argument (E0440) or a resource in a prelude collection (E0422) is that diagnostic's root cause and gets no E0240 |
| SB-4 | Sized integers' and `Float32`'s members | DOC-SPEC 4 and 12 conflicted with section 13; ruled in #261 (below) |
| SB-5 | `Ordering.reverse` | Spec defect; ruled in #262 (below) |
| SB-6 | A type path through a refinement | Stays open as SL-9, deferred (#263) |

Each supersedes or narrows MB-2, GN-17, SL-4, SL-5, SL-6, SL-24 and SEL-2 in `docs/decisions.md`.

**Intervals (SB-2).** E0700 is not built (ranges are checked where values enter a refinement,
design 052), so a constant has no static interval of its own here. It lowers to an integer
literal, so constant evaluation sees its exact value: `let below: Int = Int.min_value - 1` is
E0261 (`check/1364`), and a refinement's entry check sees the value at run time.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0140-prelude-members-closed` | accepts | listing members, built-in `show`/`cmp`, a package impl on `Int`, a blanket impl, `impl I for List<Int>`, `Int.make()` from a package impl, a refinement through its base |
| `check/1360-prelude-unknown-member` | rejects | E0199 on `Int`, `Bool`, `String`, `List`, `Option`, `Natural`, `Receiver` values and `Int.nope`/`List.nope()` paths; one E0199 in `x.lenght() == 0`; a `select` arm with no E0620 |
| `check/1361-shadowed-prelude-path` | rejects | `type Seq` then `Seq.range(3)`: E0196 alone |
| `check/0141-std-type-arg-bounds` | accepts | `Map<String, V>`, `Set<Int>`, `Reader<S: Source>`, `Map<K: Ord, V>` in a generic |
| `check/1362-std-type-arg-bounds` | rejects | E0240 on `stream.Reader<Int>`, `Map<Thing, Int>`, `Set<Thing>`, `Map<K, V>` with `K` unbounded; E0200 on `List<Int, Int>` and `stream.Reader<Int, Int>` |
| `check/0142-int-constants` | accepts | `Int.max_value`, `Int8.min_value`, `UInt64.max_value` typed as their type, in a constant |
| `check/1363-int-constants` | rejects | `Int.nope_value` E0199; `Int8.max_value` where `Int` is wanted E0200; `Float.max_value` E0199; `x.max_value` E0199 naming `Int.max_value` |
| `check/1364-int-constant-overflow` | rejects | `Int.min_value - 1` in a constant: E0261 |
| `test/00xx-int-constants` | runs | the values, including `UInt64.max_value` and `Int.min_value` |

Built cases also cover, after the design review: refinement and `time.Duration` keys and
`Set<Float>` (accepted, `0141`); `Map<(Int, Int), V>`, `Set<Bool>`, `Set<Option<Int>>`,
`List<Set<Thing>>`, `json.decode<Set<Thing>>`, `impl I for Set<Thing>`, and `Set<Io>` /
`Map<Handle, Int>` with only their E0440 / E0422 (`1362`); `x.show` and `Int.show(x)` (`1360`).

Existing cases changed because they relied on an unlisted member being silent: `0022`, `0061`
(its `Sku` is now a `String` refinement, as in DOC-SPEC 7, since a newtype has no `Ord`),
`0064`, `1050`, `1100`, `1167`, `1195`, `1262`, `1266` and `test/0034` (`List.join` is
`string.join`); `0114` and `1272` grow through `Option` instead of an unbounded `Set<T>`;
`1048` ends in `return v` (the cascade it exposed is #264); `test/1003` drops its `#98` test.

## Review

- spec-reviewer (design, 702b1cd): fix-then-ship — 7 MAJOR: sized-integer members and `Ordering.reverse` raised as rulings (#261, #262); refinement type paths deferred (#263); duplicate E0240 beside E0440/E0422 fixed; constant intervals recorded and E0261 pinned (`1364`); `Int.show(x)` fix and `x.show` advice built; SB-3 cases added. 3 MINOR fixed (superseded rows named, `x.max_value` pinned, refinement syntax).
- spec-reviewer (review, baed05f): fix-then-ship — 6 MAJOR fixed in the fix pass: `Int.make()` through a package impl accepted again, no E0240 through a type name dropped by E0196, literal receivers and `Bool` paths closed (also rust-reviewer's), RT-8's unknown tail re-pinned in `1100` (`o.reverse()`), SB-4 pinned in `1360`. 5 MINOR fixed in the records (SB-2 and SB-3 rows, TL-5, #264 names `match`, 0140 row).
- rust-reviewer (review, baed05f): fix-then-ship — 2 MAJOR fixed (literal receivers, `Bool` type paths); MINOR: `PRELUDE_BOUNDS` carries each parameter's name; long E0240 text for deeply nested arguments accepted for the spike; edited existing cases listed above.

## Rulings (DOC-SPEC rev 471)

- #261 (SB-4): every integer type has `abs`, `min`, `max`, `clamp` over itself (`Int.abs` gives
  `Natural`); `pow`, `checked_*`, `to_float`, `parse` stay `Int`'s; `Float32` unchanged. Added to
  `prelude.agli` per type; the interpreter's natives already work per integer type.
- #262 (SB-5): `Ordering.reverse` is listed; `Ordering` joins the closed prelude owners and its
  native runs. `check/1100` pins RT-8's unknown tail through a std record field instead.
