# 069: api reach precision (narrow dispatch, foreign abandon, api-only recording)

**Implements:** DOC-SPEC 3 and 14 (`agl api` derived lines), 8 (`foreign` line, foreign resource
abandon), 10 (abandon actions, rules 3 and 5), 6 and 13 (prelude interfaces, std bounds).
**Pitfalls:** IMP-10. **Invariants:** INV-11 (a missing `traps` or `foreign` line hides a bypass).
**Picks up:** #86 (API-D3), #85 (API-D2), #88 (API-D5). **Leaves:** #84 (API-D1). **Status:** built
(spec rev 489)

## Scope

Three refinements of design 026's reach graph:

1. **#86: narrow implicit dispatch.** An operator, an `f` placeholder or a std call reaches only
   the impls of the interface it can call, for the types it is given, not every package impl of
   `Ord`, `Show`, `Add`, `Sub` and `Mul`.
2. **#85: `foreign` for abandoning a foreign resource.** A foreign resource's abandon action is its
   C symbol (DOC-SPEC 8), so a function that may abandon one reaches foreign code.
3. **#88: api-only recording.** The reach sites that only `agl api` reads are not recorded on
   `agl check`, `agl test` or `agl run`. No rule changes.

Not here: **#84** (a dependency's own `api.agli`). Dependencies are not loaded (#62, LOCK-1, open).
The manifest keeps handles only, with no paths, so there is no file to read. #84 stays open with a
comment that it is blocked on #62. A path dependency's `api.agli` could be read from disk, but
without `agl.lock` nothing pins its revision or checks its hash (E0922), and a stale or edited file
would lower the caller's lines. That would break INV-11.

## Design

All new logic lives in `types/infer/reach.rs`, a `Walk` extension, and in `api/graph.rs`.
`infer.rs` keeps one-line hooks. `linear.rs` and `consts.rs` are untouched.

**Reach kinds.** `Reach` loses `Implicit` and gains four kinds that only the api graph reads.
`consts::check` ignores them, so E0260 is unchanged and keeps decision TL-6:

- `Dispatch(Item)`: one impl method that implicit dispatch can run.
- `Hub(Def)`: every package impl of one interface. It is one hub node per interface, so a site adds
  one edge and the graph stays linear (the reason design 026 introduced the hub).
- `Foreign`: the holder may abandon a foreign resource.
- `MaybeForeign`: the holder owns a value that may be a foreign resource. That is a type parameter,
  an undecided type or a `stream.Boxed`. It counts as `Foreign` when the package declares a
  `foreign resource type`, or a dependency may (`dep_foreign`).

**#86: sites, then settle.** A site records `(span, ifaces, ty)` during the walk. Types are often
still variables there, so the sites are resolved after the file, against settled types. The
interfaces per site:

| Site | Interfaces |
| --- | --- |
| `<` `<=` `>` `>=` / `+` / `-` / `*` on non-built-in operands | `Ord` / `Add` / `Sub` / `Mul` |
| `f"{x}"` | `Show` |
| A std or prelude method named as an interface method (`x.show()`, `x.cmp(y)`) | that interface, on the receiver |
| Any other std or prelude method | none of its own, but the receiver is walked for keys and hidden sources (below) |
| Any call with type parameters (std, prelude, package, constructor) | each bound of each type parameter, on the settled type argument (kept from `record_bound_uses`) |
| An argument of a callee with no signature (an untyped callee), or a std member that is not modelled | every interface a package impl implements, a dependency's or `stream.Source` included |

A std or prelude call whose signature is known adds nothing for its arguments beyond its bounds:
std code calls package code only through a bound or a function value, and function values already
go through the value hub. Resolving `(ifaces, t)` walks the settled `t`:

- **A package type.** For each interface, the methods of `env.impl_for(t, I)` become `Dispatch`
  edges. A refinement goes to its base, and a blanket impl applies. The walk then enters the type's
  arguments. It does not enter fields: the compiler derives no `Show` or `Ord` for a record, a
  tuple or a list. Each gets E0240 or E0200 without an impl (probed while writing the cases). A
  generic package impl (`impl<T: Show> Show for Box<T>`) calls its argument's method through a
  bound, which its own body records as a `Method` reach.
- **`Map<K, V>` and `Set<T>`.** Whatever the method, `K` and `T` are walked for `Ord`. A map is
  key-ordered and a set is ordered (DOC-SPEC 4), though their prelude impls declare the bound only
  on `from`.
- **`stream.Boxed`.** It hides a package source or sink, so it is treated like `Param`:
  `Hub(stream.Source)`, `Hub(stream.Sink)` and `Open`.
- **Any other named type, a tuple or a union.** Enter the arguments or members. A function type is
  not entered.
- **Past the depth cap (32).** What the type holds is unknown, and a key below the cap would be
  ordered. So it reaches every implemented interface, plus `Open`, as a callee with no signature
  does.
- **`Param`.** `Hub(I)` for each interface, plus `Open`. A type parameter may be any type with that
  bound.
- **`Unknown` or an unsettled `Var`.** `Hub(I)` for each interface, plus `Open`. This is the old
  behaviour, narrowed to the site's interfaces.

**#85: the foreign facts.** A foreign resource is abandoned by its C symbol at the end of scope,
on `?`, on a trap (overflow included, which no `traps` line lists) and on cancellation (DOC-SPEC
10, rules 3 and 5). So owning one is enough to reach foreign code. Lent values are excluded,
because their owner abandons them. A function's own `foreign` fact is set when either holds:

- **(a)** a `take` parameter (a lambda's included), or a `take self` receiver, has a type that
  holds a foreign resource. The type pass reads the parameter's binding type, and the receiver
  from the linearity facts.
- **(b)** a call in its body returns such a value. This covers a function, a method, a constructor,
  a std call such as `rx.recv()`, and a temporary. The type pass reads the settled `node_tys` of
  each `CallExpr` after the file.

Every owned value starts as one of these, so a function that binds, matches or drops one is
covered. "Holds" walks `Option`, `Result`, collections, tuples, a std resource's type arguments
(`stream.Reader<Stream>`, DOC-SPEC 10 rule 6), a package record's fields and a sum's payloads,
and refinement bases. It stops at function types. A type parameter, an undecided type or a
`stream.Boxed` gives `MaybeForeign`. `reach.rs` holds that small walker
(`holds_foreign`); `Env::holds` is not changed.

**#88: the gate.** `Env.api` is set from `run(Want::Api)`. These sites record only when it is set:
the dispatch sites and their settle, the arg and bound sites, `StdContract`, `Dependency`, `Open`,
`TakenDependency`, `Foreign` and `MaybeForeign` (`Reach::api_only`). These record always, because
E0260 and lowering read them: `Item` (with `facts.items`), `Method`, `Taken` and `ValueCall`. A
unit test checks that `check_package` records no api-only site and `api_package` does.
`agl api`, `--check` and `--diff` all compute the new side through `api_package`, which is the CLI's
one call (`crates/agl/src/main.rs`), so none of them sees a gated graph.

## Errors and recovery

No new diagnostic. E0930 (`--check`) reports the changed derived lines. A file with errors still
yields no interface files (API-7), so a site on an `Unknown` type only ever falls back to the hubs.

## Spec gaps

- **API-10, narrowed dispatch.** This is the table and the walk above, recorded as a revision of
  API-6. Map keys and set elements are ordered whatever the method, and `stream.Boxed` hides any
  source or sink. The over-approximation is kept where a type is not known: a type parameter, an
  untyped value, a hidden source, a type past the depth cap, or a callee with no signature, which
  gets every implemented interface. A refinement's own impl stands where its base has none
  (DOC-SPEC 12: `Short = List<Int> len 0..3` with `impl Show for Short`), and `impl_for` finds it.
  Whether `+` on a refinement dispatches to its own `impl Add` is ruling #330. Today it is
  E0200, so nothing runs that impl. No existing case's line changed.
- **API-11, foreign abandon.** "Can reach foreign code" (DOC-SPEC 3, 8) includes a foreign
  resource's abandon action. Owning one counts, because a trap can abandon it anywhere. Lending
  one does not. The alternative reading is that only a `?` that leaves while one is held counts.
  It is narrower, and it misses traps and normal scope ends. A type parameter, an undecided type or
  a `stream.Boxed` may be a foreign resource, but only in a package that declares one or whose
  dependency may. Ruling #323 asks the user, with the broad reading suggested and built.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| api/0018-narrow-dispatch | accepts | `<` on `Money` with only `Other.cmp` asserting gives no `traps`; `f"{m}"` reaches only `Money.show` (not `Other.show`'s `todo`); `+`, `-`, `*` each reach their own interface (`total`, `gap`, `scale`); `sort()` on `List<Other>` reaches `Other.cmp`, on `List<Money>` nothing; `contains` (bound `Data`) adds nothing; `f"{e}"` on `Late \| Lost` reaches each member's `show`; a generic `impl<T: Show> Show for Box<T>` reaches every `Show` impl through its bound; `m.get(k)` on `Map<Other, Int>` reaches `Other.cmp`, `s.has(x)` on `Set<Money>` nothing; `r.read` on `Reader<stream.Boxed>` reaches every package `stream.Source`; `T: Ord` under `<` reaches every `Ord` impl, but no `Show` impl |
| api/0019-foreign-abandon | accepts | `[grants] foreign = ["app"]`. `foreign` for: a `take` parameter of a foreign resource, of an `Option` of one, and of a package resource holding one; a `take self` method of that resource; a call through a function value returning one; `take stream.Reader<Stream>`; `take stream.Reader<S>` with `S: stream.Source`; `take stream.Reader<stream.Boxed>`. No `foreign` for: a lent parameter; a reader over `stream.memory` |
| api/1005-dispatch-stale | rejects | E0930: the committed entry lacks `traps Assertion`, which the narrowed graph keeps (`sort()` on `List<Money>`, where `Money.cmp` asserts) |
| api/1006-foreign-abandon-stale | rejects | E0930: a `take` foreign-resource function committed without `foreign` |
| api/0020-untyped-callee | accepts | a dependency function given `Money`: every interface `Money` implements, so `Money.show`'s C call gives `foreign`; `keep<T>(x: take T)` in a package with no foreign resource type and no granted dependency: no `foreign` |
| api/0021-dependency-maybe-foreign | accepts | `[grants] foreign = ["zstd"]`: an owned type parameter gets `foreign`, a lent one none |
| api/0022-depth-cap | accepts | `json.decode` of a `Set<Other>` under 33 `Option`s keeps `Other.cmp`'s `Assertion` |
| unit (lib) | | `check_package` records no api-only reach site; `api_package` records every api-only kind |

No existing `api/` case changed. A call to a named package function that returns a foreign
resource is not a separate case: that callee owned the value first, so it already has `foreign`.

## Review

- spec-reviewer (design, r1): fix-then-ship. BLOCKER fixed in the design: `Map` and `Set` order
  their keys whatever the method. MAJORs fixed: `stream.Boxed` treated like `Param`; the fallback
  for an untyped callee covers every implemented interface; a type parameter, undecided type or
  `Boxed` may be foreign (`MaybeForeign`); API-10 and API-11 recorded; cases added (operators,
  union, generic impl, Map/Set, Boxed, readers, a non-foreign reader). MINORs fixed: 1005/1006
  blessed (one E0930 each, at the first differing line); `--diff` goes through `api_package`.
- rust-reviewer (review, 711d651): fix-then-ship. MAJOR fixed: the gate test now requires every
  api-only kind under `agl api` and none under `agl check`, so every gate is exercised. MINORs
  fixed: every push goes through `push_reach`, which drops api-only kinds unless `Env.api` is set,
  so the rule exists once (`Reach::api_only`); the `STD_CONTRACTS` string is built only under
  `agl api`; `method_site` returns early; `holds_foreign` is memoised per type in a file; the depth
  cap over-approximates.
- spec-reviewer (review, 711d651): fix-then-ship. BLOCKER fixed: past the depth cap the walk
  reaches every implemented interface (`api/0022-depth-cap`, a `Set` 33 levels deep). MAJORs
  fixed: `api/0020-untyped-callee` pins the fallback (`foreign` through `Money.show`); the
  refinement premise was wrong, now corrected and pinned (`short` in 0018). MINORs fixed:
  `MaybeForeign` with no foreign type (0020 `keep`) and through a dependency grant only
  (`api/0021`); a `stream.Sink` hub through `Writer<Boxed>.finish`; a `take` lambda parameter
  (0019 `sink_maker`). Not pinned on its own: `MaybeForeign` from a call result of an undecided
  type. It shares the `Unknown` arm with `Boxed` and type parameters. Spec defect: ruling #330.
- spec-reviewer (review r2, ccddbd6): ship. The BLOCKER and every MAJOR are closed, and no new
  INV-11 drop was found.
- rust-reviewer (review r2, ccddbd6): ship. The MAJOR and every MINOR are closed.
