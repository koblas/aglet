# 027: Pure std and prelude signatures

**Implements:** DOC-SPEC 13 ("Numbers and text", "Collections", "Sequences", "Compiler-provided
operations"), 14 (interface files, as the notation std is written in), 4 (refinement subtyping at
std calls), 6 (bounds at std calls). **Pitfalls:** IMP-23 (`Seq` and functions are never `Data`),
IMP-24, W-14. **Picks up:** #92, the pure half of #50 (STD-1, decisions T-19, MB-6, GN-17, IP-4).
**Status:** built (spec rev 297)

## Scope

Calls of the methods of `Int`, `Float`, `String`, `Bytes`, `List`, `Map`, `Set`, `Option`, `Result`
and `Seq`, of their associated functions (`Int.parse`, `Map.from`, `Seq.range`, `Bytes.empty`, …),
and of the functions of `std.string` are typed from DOC-SPEC 13. So `name.trim().len()` is
`Natural`; `xs.push(1)` on a read parameter is E0400; `name.trim()` where a `sql.Statement` is
expected is E0910; a wrong argument count, label or type is E0200; an unmet bound (`xs.sort()` on
`List<fn() -> Int>`) is E0240/E0250; `xs.pop()` as a statement is E0330; `xs.append(xs)` is E0410.

Not in scope: `std.fs`, `std.net`, `std.http`, `std.proc`, `std.task`, `std.testing`, `std.json`,
`std.time`, `std.sql`, `std.c`, std resources and the capability methods (`Fs`, `Clock`, …): #50,
build step 5. The purity convention ("a function that decides how often to call its argument
accepts only a pure function"): no purity check exists yet (#99). Closing the
modelled prelude types to unknown members (E0199 on `xs.lenght()`): deferred, see SL-6. The
DOC-SPEC 4 bound on a written `Map<K, V>` or `Set<T>` type (`K: Ord`): deferred with GN-17 (new
issue); this slice checks it where a map or set is built (SL-4).

## Design

**Std as interface text (SL-1).** The signatures live in `crates/agl-check/std/*.agli`, embedded
with `include_str!`: `prelude.agli` (the methods) and `string.agli` (`std.string`). The text is
section 13 nearly verbatim, in the notation `agl api` writes (design 026): bodiless `fn` lines,
`Owner.name(…) -> R` for an associated function, and a header line `impl<T> List<T>` that gives
the owner (and its type parameters) of the member lines after it, up to the next header or item.
`api.agli` already prints that header line for a generic inherent impl; std uses it for every owner
(`impl Int`), since a prelude type has no `pub type` entry to follow. Prose lines are spelled out
(SL-3). A bound written as a comment in section 13 (`// T: Data`) becomes a header with the bound:
`impl<T: Data> List<T>` before `fn contains`.

One source serves the checker now and the interpreter's natives later (#93, #94: a native is keyed
by owner and name, as here). A Rust table would be a second transcription of section 13 to keep in
step, and a reviewer could not diff it against the spec.

**Parser: `Root::Interface`** (agl-syntax, `parse_interface`). The item grammar of a file, plus:
a `fn` with no body (a `FnDecl` without `Block`); an `impl [TypeParams] Type` header with no `{`
(an `ImplDecl` without members); and `Upper "." lower [TypeParams] "(" Params ")" [ "->" Type ]`,
a new node kind `AssocSig`. `Root::File` is unchanged: a bodiless `fn` in a source file is still
E0050. Nothing else parses `.agli` yet; `agl api --check` keeps comparing text.

**Lowering (agl-check, `types/std_sigs.rs`).** `StdSigs::load()` parses each embedded file once
per `Env` and lowers it into `HashMap<(Owner, String), StdFn>` (methods and associated functions)
and `HashMap<(&str module, String), StdFn>` (free functions), then drops the AST, so no per-unit
pass (fmt, unused, E0310, api) ever sees std text and no span points into it. `Owner` is `Prim`
(Int, Float, String, Bytes) or a prelude head (List, Map, Set, Option, Result, Seq). `StdFn` holds
a `Sig` and the bounds of its type parameters. Type names resolve to `Prim`, prelude types and `()`;
parameters to `ParamId { unit: STD_UNIT, owner, index }` with two owners per member: the header's
(`T`, `K`, `V`, `E`) and the member's own (`U`, `A`, `S`), the member's own last so explicit type
arguments (`xs.map<String>(…)`) bind them (the `own` filter of `sig_value`). `Env::written_bounds`
answers for `STD_UNIT` from the table, as it does for `TEST_OWNER`. A unit test asserts the
embedded text parses with no diagnostic and lowers with no `Unknown`.

**Lookup.**
- `Env::method_here`: after the package's own methods (none can exist on a prelude type) and before
  interface impls, a modelled std member of the head gives `Found::Prelude(sig)`; a refinement
  reaches `Int`'s through `method_of` as today.
- `value_member`'s `Found::Prelude` arm does what `receiver_call` does: `known_receivers`,
  `mut_receiver` for `mut self` (E0400), `take_receiver`, and E0199 for an associated function
  called on a value (`3.parse("1")`). It keeps `implicit_reach` (api traps, design 026).
- `field_expr`: a base naming a prelude type that no package type shadows (`Int.parse`, `Map.from`,
  `Seq.range`) looks up the associated function; a method through the type (`Int.abs(3)`) is E0199
  with the second-spelling wording of MB-8; an unknown member stays `Unknown`.
- `Target::Std("string")`: `string.join(…)` is typed from the table (an import names a module,
  never a function, so there is no other spelling).
- A member the table lacks stays `Unknown` and counts for MB-6 as today.
- An associated function named as a value (`xs.map(Int.parse)`) is a function value; a method
  named through its type as a value (`xs.map(String.trim)`) is E0199, as for package types.

## Errors and recovery

No new code. E0200 (count, label, type), E0400, E0410, E0330, E0240/E0250 (unmet bound), E0199
(associated function on a value, method through a type) and E0910 now fire at std calls through the
existing paths; each call site gives one diagnostic. A failed call is typed by its signature's
result, so `name.trim(1).len()` gives one E0200 and stays `Natural`; the variables it leaves
undecided are recorded, and a `let` whose undecided variables are all such gets no E0210, so
`let ys = xs.map(3)` gives one E0200 (package calls too, which cascaded before). `Int` passed where `Natural` is
expected is not reported: the checker does not judge refinement narrowing at any call yet. A
refinement inside a type argument is not a subtype (DOC-SPEC 4 allows subtyping in three places
only), so `fn f(s: String) -> Option<Int> { s.find("x") }` is E0200: spec-true, and pinned. An unmet
bound of a header parameter is worded as for an impl (MB-5): "the `impl` behind `sort` needs of its
`T`".

## Spec gaps (decisions SL-1 to SL-12)

1. **SL-1 Std source.** Interface text in the `api.agli` notation, header lines for owners (above).
2. **SL-2 `std.list`, `std.math`, `std.bytes` list no functions.** Section 13's table says they hold
   free functions, but none is listed. They stay open (any member is `Unknown`, as today). Ruling
   asked in #97.
3. **SL-3 Prose lines.** Float: `abs(self) -> Float`, `min`/`max(self, other: Float) -> Float`,
   `sqrt(self) -> Float`, `pow(self, exponent: Float) -> Float`, `is_nan`/`is_finite(self) -> Bool`,
   `floor`/`trunc(self) -> Option<Int>` (as `round`). Set: `intersect`, `minus` as `union`. Seq: `max`
   as `min`.
4. **SL-4 Bounds in comments.** Enforced as written bounds: `contains` (`T: Data`), `sort`,
   `Seq.to_set`, `Seq.min`, `Seq.max` (`T: Ord`), `string.debug` (`T: Data`). DOC-SPEC 4's
   `Map` key and `Set` item `Ord` is checked once, where a map or set is built: `Map.from` and
   `Set.from` sit under `impl<K: Ord, V> Map<K, V>` and `impl<T: Ord> Set<T>`; the other members do
   not repeat it, so one bad map gives one E0240. A unit test pins the exact set of bounded
   members, so a header bound cannot leak onto the next member.
5. **SL-5 Sized numbers.** Section 13's `Int` members belong to `Int` and its refinements,
   `Float`'s to `Float`. DOC-SPEC 4's "Every integer type T" listing (`checked_*`, `wrapping_*`,
   `bit_*`, `shift_*`, `to_int`, `T.of`, `T.truncate`, `to_float`) is spelled out for each of `Int`,
   `Int8`…`UInt64` (`UInt64.to_int` gives `Option<Int>`), and `Float32` gets `to_float` and
   `Float32.nearest`. The constants `T.min_value`/`T.max_value` have no line in the notation and
   stay `Unknown` (#98).
6. **SL-6 Membership stays open.** A name the table lacks on a modelled type is `Unknown`, not
   E0199: `x.show()`, `x.cmp(y)` and a user's `impl I for Int` method are found through impls the
   checker does not index for prelude types yet, so closing would report correct code. Deferred
   (#100).
7. **SL-7 Two spellings of one owner.** An associated function is called through its type
   (`Int.parse(t)`); called on a value it is E0199. A method called through its type is E0199
   with MB-8's safe fix to the receiver form (`Int.abs(-3)` becomes `(-3).abs()`).
8. **SL-8 Explicit type arguments.** They bind the member's own parameters (`xs.map<String>`,
   `Seq.unfold<Int>` binds `S`); an associated function with none binds its owner's (`Seq.empty<Int>()`,
   `Map.from<String, Int>([])`); on a method with none they bind nothing. An owner parameter nothing decides is E0210 (`let s =
   Seq.empty()`), as for a package call. Their number is not checked, at std or package calls
   alike (`xs.first<String>()` passes): GN-11, #44.
9. **SL-9 A prelude refinement's type path** (`Natural.parse`, `Natural.abs(n)`) does not reach
   `Int`'s members: only `.of` (design 013) is modelled there; anything else stays `Unknown`.
10. **SL-10 A literal receiver** of a std member is an `Int` or a `Float`: `3.abs()`, `2.5.sqrt()`,
   and the receiver of MB-8's fix (`Int.abs(-3)`). Without this, an undecided literal has no owner
   and its member would be `Unknown`.
11. **SL-11 A prelude refinement meets a bound through its base** (`Natural: Ord` through `Int`),
   as a package refinement already did; the built-in table answered `No` first. Surfaced by
   `examples/028` (`sort_by(fn(s) { s.len() })`) and pinned by `check/0063`.
12. **SL-12 A failed call's result** keeps its signature's type; the variables it leaves undecided
   get no E0210 at a later `let`, and a later annotation still decides them. For package calls too.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0061-std-methods` | accepts | chained calls typed (`let n: Natural = name.trim().len()`, `let i: Int = s.len()`), every owner's methods, associated functions, lambdas inferred (`xs.map(fn(x) { x + 1 })`), `string.join`, `string.concat`, refinement receiver (`n.abs()` on `Natural`), `xs.map(Int.parse)`, explicit type arguments (SL-8), `var m: Map<String, Int> = Map.from([])`, and DOC-SPEC 6's `largest` and DOC-SPEC 7's `powers_of_two` and `low_stock` verbatim (a rejection there is a spec defect, not a baseline) |
| `check/0062-std-mut-receivers` | accepts | `xs.push(1)` on a `mut` parameter and a `var`; `xs.push(xs.len())` (DOC-SPEC 5); `self.items.push(x)` in a `mut self` method |
| `check/0063-std-bounds` | accepts | `sort` under `<T: Ord>`, `contains` on `Data` items, `Map.from` with `Int` keys |
| `check/1159-std-call-mismatch` | rejects | E0200: count, label, argument type, a chained result at the wrong type (`let b: Bool = name.trim().len()`), `string.join`, `Option<Natural>` returned as `Option<Int>`; `xs.map(3)` gives one E0200 and no E0210 |
| `check/1160-std-mut-receiver` | rejects | E0400: `xs.push(1)` on a read parameter, `m.insert(k, v)` on a `let`, `self.items.push(x)` in a `self` method; E0410: `xs.append(xs)` |
| `check/1161-std-sql` | rejects | E0910: `name.trim()` where a `sql.Statement` is expected |
| `check/1162-std-bounds` | rejects | E0240/E0250: `sort` on non-`Ord` items and in `fn f<T>(xs: List<T>)`, `contains` on functions, `string.debug(xs.seq())` (IMP-23), `Set.from([true])`, `Map.from([((1, 2), "a")])` |
| `check/1163-std-spellings` | rejects | E0199: `3.parse("1")`, `Int.abs(-3)` with its fix `(-3).abs()`, `xs.map(String.trim)` |
| `check/1164-std-unused-value` | rejects | E0330: `xs.pop()` as a statement (narrows T-19, RT-8) |
| `check/1165-std-type-args` | rejects | E0210: `let s = Seq.empty()` |
| `check/1066-method-idioms` | rejects (existing) | MB-6: `xs.get(0).unwrap()` still E0028, now through a typed `Option` |
| existing cases | — | `check/0002` and `check/0023` (accepting) used `sep:` and pushed onto a read parameter, both now spec-true errors: sources fixed; `1005`, `1008`, `1011` likewise. `check/1073` gains E0910 on `run(name.trim())`; `check/1100`'s E0330 names `String` |
| unit tests | — | std text parses clean, lowers with no `Unknown`; `Root::File` keeps E0050 on a bodiless `fn` |

## Review

- spec-reviewer (design): fix-then-ship — 6 MAJOR folded in before code (Map/Set `Ord` at
  construction, no E0210 cascade after a failed call, SL-8 explicit type arguments, the
  `Option<Natural>` rejection pinned, missing cases, spec examples type-checked); MINORs folded in
  (bounded-member unit test, MB-5 wording, `(-3).abs()` fix, SL-9)
- spec-reviewer (review round 2, 779c241): ship — 2 MINOR fixed (SL-8 wording narrowed to
  associated functions; a typed std tail pinned in 1100)
- spec-reviewer (review, 71af2dc): fix-then-ship — 4 MAJOR fixed in the fix pass: SL-12 no longer
  erases variables (an annotation decides them again), DOC-SPEC 4's integer listing modelled
  (SL-5), SL-8's unchecked count recorded on #44, missing cases added; MINORs: package-side SL-12
  pinned in 1159, the E0196 shadow double report deferred (#100)
- rust-reviewer (review, 71af2dc): fix-then-ship — 2 MAJOR fixed (refinement bound and open
  membership pinned in 0061/0063, 1100 points at an unmodelled member again); MINORs fixed
  (nested `Rc<Sig>` tables, duplicate-member check, parser recovery test, comments); none deferred
