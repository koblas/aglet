# 324: Cycles through a std member's `Ord`, and design 068's follow-ups

**Implements:** DOC-SPEC 6 ("Checked at the definition", "Type arguments"), 10 (rule 6), 2
(`FnSig`). **Issues:** #324 (DI-3c), #325 (GN-11b), #326 (GN-27b), #333 (DI-5b).
**Status:** built

## Scope

Probed on `main` (274c7e9) before writing:

- **#324 DI-3c.** `impl<T: Ord> Ord for W<T>` whose `cmp` sorts a `List<W<W<T>>>`, builds a
  `Map<K<K<T>>, Int>` with `Map.from`, or passes `[S(self)]` to a package `srt<T: Ord>` that calls
  `xs.sort()` all pass `check`. Built-in delegation is no hole: `Option`, `List` and tuples
  implement neither `Ord` nor `Show` (E0240/E0200 at `Some(O(O(x))) < …`, `f"{[W(W(x))]}"`,
  `(O(O(x)), 1) < …`), so only package impls can close a cycle.
- **#324's limits** (term depth 16, 4,096 states) stay: a cut search proves nothing, and reporting
  one would be a false E0251 for a finite program whose one edge nests past 16. Split to **#348**;
  `check/0282`'s comment is repointed there.
- **#325 GN-11b.** An interface member has no type parameters of its own (`FnSig` in DOC-SPEC 2
  takes none; `fn conv<B>(self)` in an interface is E0050). An interface path call is reached where
  E0220 forces it, past an inherent method (IP-3), or for an associated function whose `Self` the
  expected type decides (IP-6); elsewhere it is E0199 first. `Conv.conv<Int>(w)` on a generic
  interface is accepted today, and `Labeled.labeled<Pack<Int>>("b")` gives only an E0210.
- **#326 GN-27b.** `impl<A> Conv<A> for Wrap<A>` (`Wrap` a resource type) and a method bound naming
  the impl's parameter, `impl<A> Wrap<A> { fn m<K: Conv<A>>(self, k: K) }`, both accept `w.conv()`
  and `w.m(k)` at `Wrap<Src>`, and `Conv.conv(w)` past an inherent `conv`. A generic function
  given `Wrap<Src>` bare is already E0422, but one given it inside `Wrap<S>` is not:
  `fn h<S>(w: Wrap<S>) { w.conv() }` lets `S` take a resource (SL-29) and its body gives `S` to
  `Conv`, so `h(w)` at `Wrap<Plain>` builds `Conv<Plain>` inside an instantiated body (review
  probe). The same gap for a collection in a body, `let xs: List<S> = []`, is out of scope: **#355**.
- **#333 DI-5b.** `Err(Bag(nope))` gives E0199 and E0210; `let b = Bag([])` then `return Err(b)`
  gives the binding's E0210 and a second at the `return`.

## Design

**DI-3c (`inst_cycle.rs`, `check`).** A use in `Facts::targs` whose item is not a package item is
a std member (its targs include the enclosing std `impl`'s parameters). For each `(q, a)` with
`is_std_param(q)`, each bound of `env.bounds(q)` that is a prelude interface gives
`g.through(env, site, iface, member, a)`, `member` the interface's one method from `env.rs`'s
member table (`Ord` → `cmp`, `Show` → `show`; `Data` and `Json` have no package impls and add
nothing). `through` already turns a non-parameter `a` into edges to the covering package impl and a
bare parameter into a `BoundCall` for the symbolic search, so `Map<K, V>`'s `K: Ord`, `Set<T>`'s,
`List.sort`, `sort_by`'s own `K: Ord`, `Seq.max`/`min`/`to_set` all come in through one branch.
The branch runs before the `f.items.get(n)` filter.

**GN-11b (`infer/member.rs`, `iface_member_value`).** The interface-path callee gets
`written: Some(Vec::new())`: a list written there is E0200 "`Ord.cmp` takes no type arguments, and
this gives 1", GN-11's shape, alone (the callee's open vars go quiet, so no E0210 for IP-6's
`Labeled.labeled<Pack<Int>>("b")`). Same as `T.make<Int>()` and a bound method, which already take
none. The interface's own parameters are not written: `Self` decides them (one impl per type,
DOC-SPEC 6), and `Self` is the receiver's type or, for an associated function, the expected type.
This is the exception to SL-8's "an associated function with none binds its owner's": an interface
path's owner is the interface, and its list would name the interface's parameters, which `Self`
already fixes. A path that is E0199 first registers no callee and gives no E0200.

**GN-27b (`infer/capture.rs`, `type_arg_second_class`, impl branch; the interface path in
`infer/member.rs`).** At a call into an `impl` (a method, an associated function, or an interface
path `Conv.conv(w)` whose impl is chosen), the `impl`'s parameter `A` is *given to an interface*
when `A` is named inside an interface's type argument in the `impl` header's interface, a bound of
any of the `impl`'s parameters, or a bound of the called member's own parameters. When it is, and
the type `A` is given:
1. holds a resource: E0422 at the same span as today's impl-parameter reports, "`Src` is a
   resource, and this `impl` gives its `A` to interface `Conv` as a type argument, which cannot
   hold one: …". The bound that the resource then fails (`K: Conv<Src>` met by nothing) gives no
   E0240: the E0422 is the root.
2. holds a type parameter of the enclosing function or method that may take a resource
   (`only_in_resources` holds for it, SL-29): E0422 at the definition, at the same span, "`S` may
   stand for a resource (its signature uses it only inside resource types), and this `impl` gives
   it to interface `Conv` as a type argument, which cannot hold one: …". DOC-SPEC 6: a body that
   checks is valid for every type that meets the bounds, so the instantiated `Conv<Plain>` must be
   ruled out where `h` is defined.

A per-use reading, as GN-27 reads a function's parameter named in a bound's argument (DOC-SPEC 6
lists a resource where none is accepted as a failure of a use): the declaration stays legal and
`Wrap<Int>` uses it freely. One E0422 per call (first route found).

**DI-5b (`infer.rs`, `ambiguous_member`).** Quiet when an error decided nothing about the member:
an argument whose type feeds the head's undecided type argument has an error (its type is
`Unknown` or a quiet var: `Err(Bag(nope))` gives the E0199 alone), or the value is a local whose
binding reports its own E0210 (`return Err(b)`: the binding's E0210 alone; it is the root). An
error in an argument that does not feed it leaves the E0210 (`Err(Two([], "s"))` with
`Two<T> = { items: List<T>, n: Int }`: E0200 at `"s"` and E0210, two causes; a safe fix to the
first must not bring the second, MD-4). The builder checks emission order and uses the open vars
the binding will report (`quiet_vars` or the pending binding list), not a second walk. The extra
E0200 after an E0199 inside a constructor's argument (`Bag([], Int.abs(-3))`) is **#356**.

**#333 cleanups (`inst_cycle.rs`).** `bodies` returns a `Vec<Option<u32>>` indexed by node; one
type visitor (`any_sub`/`fold` style, reusing a walker in `ty.rs` if one fits) replaces `holds`,
`depth` and `infer.rs`'s `holds_owner`; the search stores states without cloning the term on pop
(index into the state vector). No expected file changes.

## Errors and recovery

- E0251 (std `Ord`): one per cycle as before; no change to existing expected files.
- E0200 (interface path list): once per `TypeArgs`; the call's open vars go quiet.
- E0422 (impl parameter to an interface): once per call; no E0240 follows.
- E0210 (DI-5): once per root cause; none after an error inside the value or a binding's E0210.

## Spec gaps

- **DI-3c**: a std member's bound uses the bound's interface at its type argument, as a package
  function's does; no new reading, the graph was incomplete.
- **GN-11b**: an interface path's member takes no written type arguments: it has none of its own
  (`FnSig`), and the interface's are decided by the receiver's impl.
- **GN-27b**: an `impl`'s parameter that the `impl` gives to an interface, in its header or a
  bound, may not take a resource at a use; the `impl` itself is accepted. DOC-SPEC 10 rule 6 lets a
  resource type's `impl` parameter take one, and also forbids "a type argument of anything else";
  the first gives way where the second applies, decided per use as GN-27 does for functions.
- **DI-5b**: no spec question; one diagnostic per root cause.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0044-std-ord-no-cycle` | accepts | `sort` of `List<W<T>>` and `Map<W<T>, Int>` inside `impl Ord for W<T>` (same size, no growth); a generic `srt<T: Ord>` called at `S<T>` from `S`'s `cmp` |
| `check/1130-std-ord-cycle` | rejects | E0251 through `List.sort`, `Map.from`, `Set.from`, `Seq.max`, `sort_by`'s key, and a generic `srt` whose `xs.sort()` is on a bare parameter |
| `check/0045-interface-path-no-type-args` | accepts | `Ord.cmp(a, b)` past an inherent `cmp` (IP-3), no list |
| `check/1131-interface-path-type-arg-count` | rejects | `Ord.cmp<Grade>(a, b)`, `Ord.cmp<Grade, Grade>(a, b)`, `Conv.conv<Int>(b)` (a generic interface, E0220-forced), `Labeled.labeled<Pack<Int>>("b")` (IP-6): E0200 alone each; a path that is E0199 with a list: E0199 alone |
| `check/0046-impl-param-to-interface-ok` | accepts | `impl<A> Conv<A> for Wrap<A>` and `fn m<K: Conv<A>>` used at `Wrap<Int>`; `Wrap<Src>`'s other methods |
| `check/1132-impl-param-to-interface-resource` | rejects | E0422 at `w.conv()` (header), `w.m(k)` (member bound, no E0240), a call into `impl<A, B: Conv<A>>` (impl bound, no E0240), `Conv.conv(w)` past an inherent `conv`, an associated function of the header's `impl`, each at `Wrap<Src>`; E0422 at `w.conv()` inside `fn h<S>(w: Wrap<S>)` (the definition) |
| `check/1133-union-member-after-error` | rejects | `Err(Bag(nope))`: E0199 alone; `let b = Bag([])`, `return Err(b)`: one E0210; `Err(Two([], "s"))`: E0200 and E0210; `Err(Two([], Int.abs(-3)))`: E0199 and E0210 |
| `check/0282-bound-call-no-cycle` | accepts | unchanged; comment cites #348 |
| `check/0281-call-type-args` | accepts | DI-5's accepting side, unchanged |

## Review

- spec-reviewer (design, 19024ba): fix-then-ship. 3 MAJOR fixed in the note: the route through a
  generic function whose parameter may take a resource (E0422 at the definition), the interface
  path and associated-function routes for GN-27b, and GN-11b pinned on a generic interface and on
  IP-6 with the SL-8 exception stated. MAJOR outside the slice: a collection of such a parameter in
  a body (#355). MINORs: DI-5b quiets only when the error feeds the undecided member (case added);
  1133 gains the wrong-argument shape; an existing E0200 after E0199 in a constructor (#356).
- rust-reviewer (review, 9e2ff02): fix-then-ship. 1 MAJOR fixed in 5539b28: an accepting
  mutual non-growing pair in 0044. MINORs fixed: `error_fed` tests cheap conditions first; one
  `settled_use` helper for the E0422 pre-pass and the E0240 loop. Deferred: the wall-clock
  timing test in `lib.rs` (#370).
- spec-reviewer (review, 9e2ff02): fix-then-ship. 2 MAJOR fixed in 5539b28: DI-5b quiets only on
  an `Unknown` or quiet-variable argument (`if 1` shape keeps its E0210, pinned in 1134); a
  resource type's own `impl` parameter given to an interface takes the "may stand for a resource"
  E0422 at the definition (pinned in 1132, accepting `Bag<A>` in 0046). MINORs fixed: the
  `Two(items: [], n: gone)` shape in 1133; GN-27 and DI-5 rows point at GN-27b and DI-5b.
  Departures recorded: the list sits on the pending `PathCall`; an E0199 second-spelling fix
  deletes the list; on the generic-`A` route `self.m(Coin(1))` keeps its E0240 (a second cause).
