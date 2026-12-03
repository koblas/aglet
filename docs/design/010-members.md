# 010: Slice 008c, members

**Implements:** DOC-SPEC 3 (visibility, `pub opaque`), 4 (newtype `.value`, tuples), 5 ("Methods
and associated items": lookup order, E0220, impl constants), 6 (`impl I for T`, blanket and
conditional impls), 9 (`find_cause` is built in), 14 (E0028, E0040), and the E0196, E0197 and
E0199 rows of the code table for members of a type.
**Picks up:** T-14, L-19 (method half), VIS-1 (part), design 009's "Carried to 008c".
**Status:** built

## Split

008c's row in `docs/open-items.md` holds four code families with separate plumbing. This note
builds the first, which everything else needs: **complete member lookup**. The rest moves:

| Part | Covers |
| --- | --- |
| 008c Members, this note | Member lookup on a receiver (inherent, then `impl I for T`, blanket and prelude/std targets included); impl constants; E0199 on an unknown member of a closed type and of `T.member`; E0220; E0197 on a private method, constant, interface method or associated function and on a field of a `pub opaque` type; E0028 and E0040 on method calls (checker), with `.expect(`/`.take(` in the parser; E0196 for impl members |
| 008e Method calls | E0400 on a `mut self` call (TY-1 #4; needs `check_place`'s reason in `Resolved`) and a temporary receiver `make().bump()`; E0170 on method-call syntax (CHK-2): every method-call E0170 gets the safe rename, since a method's clause naming a free function is E0171; the method clause's E0171; PAT-1 |
| 008d Values | Unchanged, less `Type.member` visibility (done here) |

## Design

**Impl index** (`items.rs`, `types/env.rs`). `impl_decl` recorded only inherent `impl T`
functions. It now also records the `ConstDecl`s of an inherent `impl T` (same `methods` map,
`ItemKind::Const`), and each `impl I for T` as an `ImplFor` with its `FnDecl`s owned by the
`ImplDecl`. A second member of one name in one table is E0196, as before (`check/167`).

`Env::index_impls` builds `Env::impls` once, keyed by the lowered target (`impl_scope`'s
`self_ty`): a `Def` (`Pkg`, `Prelude`, `Std`), a `Prim`, a tuple's arity, `()`, or *blanket* for a parameter of the
`impl` itself. Each entry keeps the interface's `Def` and the impl's functions. Its member names
are the interface's declared methods (its `FnSig`s; a small table for the prelude's `Ord`, `Show`,
`Add`, `Sub`, `Mul`) plus the impl's own functions, so a missing method (E0230, not built) or an
unresolved interface path does not cascade into E0199s.

**Lookup** (`Env::member`) follows F-9: `r.f(x)` is a method call and a function-valued field is
called as `(r.f)(x)`. So the context decides the candidates (MB-1):

- **In a call**, methods: an inherent method or constant, else every index entry whose key is the
  receiver's head, plus every blanket entry, whose names include `m`. Two entries with distinct
  interfaces → E0220 naming them, pointing to `Ord.cmp(…)`. A field found instead → E0199 "no
  method `f`; to call the field, write `(….f)(…)`".
- **Outside a call**, fields. A method found instead → E0199: there are no method values (MB-11).
  An impl constant named on a value → E0199 "write `T.zero`".
- An associated function or constant reached through a value → E0199 "write `T.make`".
- **`T.member`** (`type_member`): the inherent table, then the index. An associated function or
  a constant is typed; a method that takes `self` → E0199 "call it on a value" (MB-8). An
  interface path, `Ord.cmp(a, b)`, is not a type path: silent and `Unknown`, as the way out of
  E0220 (slice 008d types interface calls).
- Built in: `find_cause` is never reported; a newtype's `.value` is its field.

**Closed member sets** (MB-2). E0199 fires only when the receiver's members are known in full: a
package `TypeDecl` that is a record, a sum or a newtype; a tuple or `()` (DOC-SPEC 4: taken apart
by pattern only). Prelude and std types (methods not modelled yet), type parameters (bounds are
slice 009's), foreign types, refinements, unions and `Unknown` are open. A blanket impl adds its
interface's methods to every set.

**Visibility**, for a member used outside its module:

| Member | Visible when | Else |
| --- | --- | --- |
| Inherent method, constant or associated function | It is `pub` | E0197 "`money.Money.secret` is private to module `app.money`; mark the method `pub` there" |
| Method or associated function of `impl I for T` | `I` is `pub`, declared in the use's module, or prelude/std; the use need not import `I`'s module | E0197 "`hide` is a method of interface `money.Hidden`, which is private to module `app.money`" |
| Field (a newtype's `.value` included) | The type is not `pub opaque` | E0197 "the fields of `money.Token` are private: the type is `pub opaque`" |

A field of a type that is not `pub` is not reported here (MB-4).

**Idioms** (DOC-SPEC 14). When lookup finds nothing and the name is an idiom, the idiom code
replaces E0199:

| Name | Code | Advice |
| --- | --- | --- |
| `unwrap` | E0028 | `match`, `?` or `.or(…)` |
| `iter`, `collect` | E0040 | `.seq()`, `.to_list()` |

They fire only on a call (`x.unwrap` with no call is a field read: E0199 on a closed type,
silent on an open one), and on a closed package type; on a prelude, std or primitive type, or a refinement of one
through its base (`names.iter()` on `List<String> len 1..=3`); and on an `Unknown` whose origin
is the prelude or std (MB-6). The origin is a set of member nodes, `std_unknown`: an unmodelled
prelude/std member (`xs.get`) or a std module's member (`fs.read`), followed through calls, `?`,
parentheses and a plain `let` (`let g = xs.get(0)` then `g.unwrap()`), so `xs.get(0).unwrap()` is
E0028. A dependency's or package's `Unknown` has no
origin: `let v = m.nope; v.unwrap()` is E0199 alone. A name a user method supplies is found by
lookup and is never an idiom (`impl Walk for List<Int> { fn iter(self) … }` makes `xs.iter()`
valid). No fix: the replacement cannot be checked to exist.

`expect` and `take` are keywords: in `postfix_rest` a `.` followed by either reports E0028 or
E0040 instead of E0050, then bumps the keyword as the member so the call after it parses. The
checker skips a keyword member.

**Once per root.** A member's E0199 or E0197 is reported once per (receiver head, member,
message) per file: the same mistake about one member is one root cause, and distinct mistakes
(`c.size` as a value, `Crate.size(c)`) each get their own. E0220 and the idiom codes are reported
at every site, as the parser does, since each site needs its own rewrite.

## Errors and recovery

| Code | When | After it |
| --- | --- | --- |
| E0199 | Unknown member of a closed set; field called as a method; method used as a value; associated item through a value; method through `T.m` | `Unknown`; the call's arguments are still typed |
| E0220 | Two interfaces supply `m` | `Unknown` |
| E0197 | Visibility, above. A private impl constant named on a value (`m.limit`) gets E0197 and E0199 at one span: two roots, the spelling and the visibility | The member's real type: visibility and type are separate roots, so `secret.nope` on an opaque field may add its own E0199 |
| E0028, E0040 | Idiom name, nothing found | `Unknown` |
| E0196 | Second member of one name in an `impl` | The first stands |

An E0199 or E0197 on the receiver *expression* (`nowhere.thing`, `m.nope.x`) leaves it `Unknown`
with no origin, so nothing follows.

## Spec gaps

| Id | Question | Reading |
| --- | --- | --- |
| MB-1 | A field and a method of one name (`type R = { len: Int }`, `fn len(self) -> String`) | F-9's reading: `r.len` is the field, `r.len()` the method; no precedence. A field called `r.f(x)` is E0199 pointing to `(r.f)(x)` |
| MB-2 | Which member sets are closed | Package records, sums, newtypes; tuples and `()`. `Pair<T>` with `T` a type parameter is closed too: an impl for `Pair<Int>` does not serve it, since a generic body is checked once for every `T` (DOC-SPEC 6). An unknown-member E0199 names the type with its arguments (`Pair<String>`) |
| MB-3 | **Spec gap; ruled by the user (2026-12-03).** `pub fn` inside `impl I for T`: the interface decides visibility, so `pub` is a second spelling | **Ruled:** `pub fn` inside `impl I for T` is rejected with new code E0232; its safe fix removes `pub`. Before the ruling: Accepted; no code fits, needs a ruling |
| MB-4 | A field of a non-`pub` type used in another module | Not reported; root is the `pub` signature (slice 009, VIS-1) |
| MB-5 | Conditional impls, and an impl target's type arguments | An impl applies when its target fits the receiver: the impl's own parameters and undecided parts of the receiver match anything, other arguments must be equal (`impl Step for Holder<Int>` does not serve `Holder<String>`). Bounds are not checked (E0240, slice 009) |
| MB-6 | Idioms on an `Unknown` receiver | Fire when the `Unknown` came from an unmodelled prelude/std member (node set `std_unknown`); silent otherwise |
| MB-7 | Inherent and interface method of one name | Inherent wins silently (DOC-SPEC 5's order), no E0220 |
| MB-8 | **Spec gap; ruled by the user (2026-12-03).** `Money.percent(m, 25)` / `Sheep.name(d)`: a `self` method through `T.m` | **Ruled:** `Money.percent(m, 25)` is a second spelling of `m.percent(25)` (INV-8): it stays E0199 and gets a machine fix to the method-call form. `I.m(a, b)` is allowed only where an E0220 ambiguity forces it, otherwise the same E0199 and fix. Before the ruling: E0199 "call it on a value" (INV-8: one spelling). An interface path `Ord.cmp(a, b)` is accepted, as DOC-SPEC 5 gives it for E0220. Open: the code, and whether `I.m(a, b)` is allowed without ambiguity |
| MB-9 | **Spec gap; ruled by the user (2026-12-03).** E0220 between two associated functions (`Sheep.named` from `Animal` and `Pet`) | **Ruled:** an E0220 clash between associated functions is resolved by naming the implementing type (`Dog.named("D")`); E0220's fix points there. Before the ruling: E0220 "nothing chooses between them here: rename one", since `Animal.named("D")` cannot infer `Self`: the spec gives no working way to choose |
| MB-10 | **Spec gap; ruled by the user (2026-12-03).** DOC-SPEC 4: "`A \| B` is a type only as the error argument of `Result`"; DOC-SPEC 9's `delay(failure: A \| B)` uses a union parameter and calls an interface method on it (E0351) | **Ruled:** DOC-SPEC 4 is unchanged: a bare `A \| B` is a type only as `Result`'s error argument. DOC-SPEC 9's `delay` example is a spec defect and should use a named sum. Before the ruling: A union receiver is open: no member diagnostics until slice 009 |
| MB-11 | A method named outside a call (`let g = s.noise`) | E0199: no method values; closures are `fn(…) { … }` |
| MB-13 | Two impls of one interface for one type (`impl Conv<Int> for Box` and `impl Conv<String> for Box`; or a blanket impl and a specific one) | DOC-SPEC 6 forbids it ("at most once, whatever the arguments"; coherence). Lookup uses the first in package order; the diagnostic is slice 009's coherence check |
| MB-14 | `T.Variant`, `T.Upper` on a closed type | E0199: variants are written bare or `m.Variant` (N-25), so `Mode.Slow` is a second spelling ("write `Slow`") and `Mode.Nope` is unknown |
| MB-12 | Built-in members | `find_cause` never reported (DOC-SPEC 9); `.value` is a newtype's field (DOC-SPEC 4) |

## Design 009's "Carried to 008c", answered

| Item | Where |
| --- | --- |
| Method E0170 always gets the safe rename; `new` reserved | 008e |
| Prelude/std receivers in the impl index; blanket impls | Built (`check/022`) |
| `Unknown` origin for the idioms | MB-6, built as a node set rather than a tag on `Ty` |
| One visibility rule for `impl I for T` methods | The visibility table; MB-3 |
| Field of a private type through a `pub fn` | MB-4 |
| Field against method of one name | MB-1 |
| "Refinements only over `Int`, `Float`, `String`" | Wrong: DOC-SPEC 12's `len` row covers `List`; idioms use the base type |
| `.expect(`/`.take(` in the parser | Built (`parse/177`) |
| Impl constants | Built |
| E0400 on `mut self`; `make().bump()` | 008e |
| PM-1, PM-4, PM-4b, PM-5 of 009's first draft | Superseded by the list above (009's r1 line) |

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/022-members` | Accepts | `pub fn` in `impl I for T` (MB-3); `Holder<Int>`/`Holder<String>` served by different interfaces (MB-5); an impl on `Int` serving a refinement of it; user methods named `unwrap` and `collect`; a union receiver silent (MB-10); an impl on a tuple and one missing a declared method; fields, inherent methods, impl constants (`Money.zero`), `Money.usd(2).percent(25)`; `impl I for T` methods of package and prelude interfaces; `impl Walk for List<Int>` making `xs.iter()` valid; a blanket impl; inherent over interface (MB-7); `s.len` vs `s.len()` with different types (MB-1); `(s.apply)(1)`; `Ord.cmp(a, b)`; `find_cause`; a newtype's `.value`; an interface's associated function `money.Money.build(3)`; an interface method used from a module that does not import the interface's module; an opaque type's own module reading its fields; silent members on prelude types and an `Int` refinement |
| `check/163-unknown-type-member` | Rejects | E0199 on field, method, `T.member`, once per (type, member); no cascade on the call or a following `.x`; a sum member; a field called as a method; a method as a value; an associated function through a value; a method through `T.m`; a tuple and a `()` member; E0200 where field and method types differ; an impl constant named on a value; `c.unwrap` with no call (E0199, not E0028); `Mode.Slow` and `Mode.Nope` (MB-14) |
| `check/164-ambiguous-method` | Rejects | E0220 for `Ord` and `Rank` at each site, and for three interfaces; between associated functions (MB-9); `Ord.cmp(a, b)` accepted |
| `check/165-private-type-member` | Rejects | E0197 on a non-`pub` method, constant and associated function; a private interface's method and associated function; a `pub opaque` field and a newtype's `.value`; a private impl constant named on a value (E0197 and E0199, two roots); none for a non-`pub` type's field (MB-4) |
| `check/166-method-idioms` | Rejects | E0028 `.unwrap()`, E0040 `.iter()`/`.collect()` on prelude and package receivers; `xs.get(0).unwrap()` (MB-6); `let g = xs.get(2)` then `g.unwrap()`; `time.ms(5).unwrap()`, `(xs.get(1)).unwrap()`, `json.parse(t)?.unwrap()`; `.unwrap()` on two `Option` types, each reported; `names.iter()` on a `List` refinement; silent on a package `Unknown` (E0199 alone) |
| `check/167-duplicate-impl-member` | Rejects | E0196 for two `cmp` in `impl Ord for T`, and `let size` beside `fn size` in `impl T` |
| `parse/177-member-keyword-idioms` | Rejects | Parser E0028 `.expect("m")`, E0040 `.take(3)`, no E0050, the call kept; `xs.take(2).to_list()` gives one E0040 |

Re-blessed: `check/137` (a false E0200 on `self.depth` is gone); `check/150` and `check/015` had
a tuple's `.len()` and `Box.size(b)` rewritten to their one spelling; `check/009` gains the
`print` method it calls.

## Review

- spec-reviewer (design, draft r1 + MB-1 delta): fix-then-ship. BLOCKER (`T.m` spelling of a
  method) → E0199 (MB-8, for the user). MAJORs: `find_cause` → built in (MB-12); interface names
  for an unresolved interface → the impl's own functions; `pub` in `impl I for T` → MB-3 for the
  user; `Unknown` origin → node set (MB-6); refinements over `List` → base type for idioms; E0196
  cases and an idiom-name accept → `check/167`, `xs.iter()` in 022; field call `r.f(x)` and method
  values → the F-9 split (MB-1, MB-11); MB-1 pinned with different types. MINORs: carried-items
  mapping, recovery prose, unions (MB-10), impl target arguments (MB-5), tuples closed, extra
  pins, ambiguous associated functions (MB-9), E0197 on associated functions — all taken.
- rust-reviewer (review, 36c0245): fix-then-ship. MAJORs: two impls of one interface for one
  type → coherence, recorded as MB-13 for slice 009; tuple and `()` impls dropped from the index
  → indexed by arity and unit, pinned in 022; idioms deduped per file → per site; untested
  branches (constant named on a value, std origin through a std member, `?` and parentheses,
  three-way E0220, an impl missing a declared method) → pinned in 163, 164, 166, 022. MINORs:
  the unreachable "unknown interface" arm removed; the two idiom tables point to each other;
  deprecate.rs already rejects a constant replacement. Left: the linear impl scan in `method_of`
  (fine for the spike), the `value_member` arm duplication.
- spec-reviewer (review, 36c0245): fix-then-ship. MAJORs: impl type arguments ignored (false
  E0220) → targets matched against the receiver (MB-5, pinned); a refinement missed its base's
  impls → lookup retries the base; one key hid distinct mistakes → keyed by message, E0220 and
  idioms per site; `Mode.Nope`/`Mode.Slow` silent → E0199 (MB-14); pins for MB-3, MB-9, MB-10 and
  user `unwrap`/`collect` methods → added. MINORs: E0197 on a private constant named on a value;
  origin carried through `let`; E0196 and E0197 wording; idioms only in a call — all fixed.
- spec-reviewer (review r2, d664a50): ship. MINORs fixed: the unknown-member E0199 names the
  type with its arguments, so `Pair<String>` and `Pair<T>` sites are distinct; `Pair<T>` as a
  closed set and the double report on `m.limit` recorded (MB-2, Errors and recovery).
