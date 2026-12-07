# 498: Every refinement chain walk honours the spec's limits

**Implements:** DOC-SPEC 12 (rev 528: cycles, 128 levels, 1024 types), E0254. **Status:** built

## Scope

Closes #498, #507 and #511.

- **#498.** A chain of refinement bases that never ends because it runs through a type argument
  (`type W<T> = T in ..`, `type X = W<X> in 1..=2`: X, W<X>, X, …) is E0254. So is a chain
  that, with each level's type arguments put in, is deeper than 128 levels
  (`type X = W<W<…<Int>…>>` with 128 `W`s). Today the declaration graph in
  `refine_decl.rs::bases` has an edge only to a base declaration, never through its arguments,
  so `Env::root` runs out of hops and returns `Unknown` and every use is silent.
- **#511.** `Env::holds` counts a refinement hop against its 32-level nesting cap, so a newtype
  over a 128-level chain is not `Data` and its `Ord` law tests have no generator.
- **#507.** `agl-interp`'s `forall.rs` walks refinement codecs (`matching_chain`, `codec_type`)
  under its own cap of 64.

Left out: a type written at a use (not a declaration's base) that nests a generic refinement
past 128 levels (`fn f(x: W<W<…>>)`, 129 `W`s). It is finite, so walks end; it stays silent
`Unknown` as today. Deferred to #520 (see Spec gaps).

## Design

**Chain walk in substituted form (agl-check, `types/refine_decl.rs` + `types/env.rs`).** Two
phases, so no outcome depends on declaration order.

*Phase 1, each declaration's own walk.* For each refinement declaration the graph leaves rooted
and within the limits, walk its chain in its own parameters with each level's type arguments
put in (`Env::applied_base`, as `base_too_large` walks), the declaration itself as level 1, for
at most 129 levels. Record the declarations met on the walk, in order, and how it ended:

| End | Class |
| --- | --- |
| a type that is not a refinement, or a rigid parameter | rooted |
| a base over 1024 types | large (IV-22j, as today) |
| the declaration itself again, at any arguments | rootless |
| a declaration the graph already made rootless (cycle, too deep, too large) | rootless |
| still a refinement after 128 levels | rootless |

The walk is in the declaration's own parameters, so a rigid `T` stops it: an infinite chain
revisits some declaration, and that declaration's own walk meets itself or runs past 128
levels. Meeting another declaration twice is not a cycle (`P<P<Int>>` is legal). One function
can serve size and depth: `base_too_large`'s loop becomes this walk.

*Phase 2, one report per root cause.* For each rootless declaration `d`, `next(d)` is the first
declaration other than `d` met on its walk that is rootless (by phase 1 or by the graph), or
none. That is a graph with one successor per node, as `refine_decl::cycles` takes:

- a declaration whose `next` is a graph-rootless declaration: silent (its cause is reported);
- a cycle of `next` (`A = W<B>`, `B = W<A>`; or a period over 128 levels, `A = W^70<B>`,
  `B = W^70<A>`): one E0254 cycle, at the base of the closer (SR-G3b: last in unit and source
  order), others in its file as related spans and in other files named with their file, by
  `base_cycle`;
- `next(d)` none and `d` met itself: one E0254 cycle at `d` (single member, `X = W<X>`);
- `next(d)` none and the walk ran past 128 levels: E0254 depth at `d`'s base (IV-22d);
- every other rootless declaration leads into one of those: silent (SR-G4).

Members and lead-ins join `Checked.cyclic` and `bad`, so `Env::root`, `levels`, `impl_for`
and bounds treat them as graph cycles today (IV-19, SR-G4). A cycle through an argument gets a
message that names each base as written: "`X` refines `W<X>`, whose base, with its type
arguments put in, leads back to `X`, so it has no root: a chain of refinement bases must end at
a type that is not a refinement" (several members: "…leads to `B`, whose base … leads back to
`A`"). Phase 1 runs after the graph's cycles and depths and before `sizes`; its rootless
declarations join `sizes`' skip and `rootless`, so a declaration reports one E0254 at most.

**`Env::holds` (#511).** A refinement hop does not count against the nesting cap of 32. It
counts against its own cap: hops along one chain are at most 129 (128 levels plus the root),
then `Unknown`. A refinement declaration in `cyclic` needs no check of its own: its hops run
out at the same cap, as the hop runs before `w.path` is pushed. Hop count and nesting depth are
separate parameters (or the chain is walked by a loop over `Env::levels` inside one frame).

**forall (#507).** Move the cap to `agl-ir`: `pub const MAX_REFINEMENT_LEVELS: usize = 128`.
`agl-check`'s `ty::MAX_DEPTH` becomes that constant; `forall.rs`'s chain walks
(`matching_chain`, `codec_type`, the shrink walk ~787 if it walks codecs) loop
`0..=MAX_REFINEMENT_LEVELS` (128 refinements plus the root). `Gen::value` (~203) and
`shrink_each` (~787) recurse once per codec, a refinement level included, under `MAX_DEPTH =
64`: a refinement hop there does not count toward that value-nesting depth, and is bounded by
its own count of 129. `MAX_DEPTH` stays for value nesting. `codec_type` and `shrink_each` reach a
non-`String` root; no case drives them past 64 levels (the shared constant is the guard). These walks are plain functions called from
`Interp::forall`; nothing is added to `Interp::eval`, so its frame does not grow
(`test/1019-task-failures`).

## Errors and recovery

E0254 only, once per cycle or per too-deep declaration whose cause is its own. Members,
lead-ins and everything built on them are bad: no E0200, E0199, E0231, E0240, E0700 or E0710
at them or at their uses. The walk never panics: every loop is bounded by 129 hops and the
substituted base by 1024 nodes.

A growing chain (`type G<T> = W<G<List<T>>> in ..`) reports E0251 on `main` today ("this
field gives `T` of `G` the type `List<T>`"): the instantiation-cycle check reads a refinement's
base as a field. A base is not a field, and the chain never ends, so it is E0254 alone: the
instantiation-cycle check skips the base of a member of a cycle of bases (by the graph or through an argument). A lead-in, or a declaration too deep or too large, keeps an E0251 of its own as an independent cause (SR-G2f).

`Env::holds` never recurses without bound: hops are capped at 129, so a `cyclic` declaration
is `Unknown` once they run out.

## Spec gaps

- **SR-G2f.** Where a cycle through a type argument is reported, and who its members are: as
  above (closer rule of SR-G3b; members are those whose own chain returns to them). Pinned by
  `check/1316`.
- **SR-G2f (growth).** A chain that grows through an argument (`G<T> = W<G<List<T>>>`) is E0254
  alone, not E0251: a refinement's base is not a field. Pinned by `check/1316`.
- **SR-G2g.** A chain made too deep by nesting in type arguments is E0254 at the declaration
  whose walk passes 128 levels and meets no other rootless declaration first, as IV-22d's. A
  cycle whose period is over 128 levels is a cycle (one E0254 at the closer), not two depth
  errors. **Narrower than DOC-SPEC 12:** a type written at a use that nests past 128 levels is
  not reported and silences its use's errors (an INV-11 hole, #520). Not pinned by a case.
- **IV-22g, IV-22i** become rows: `forall` and `holds` reach the root of a legal chain.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/1316-refinement-cycle-through-type-argument` | rejects | E0254 at `X = W<X>` (a lead-in `Z = W<X>` declared before it and `L = X` after, both silent), at the closer of `A = W<B>`/`B = W<A>`, at `C`/`D` split over two files, at generic `V<T> = W<V<T>>`, at growing `G<T>` (no E0251), at the closer of a 140-level-period pair; uses that ask `holds` (a `Map` key, a discard) and plain uses silent |
| `check/1317-refinement-chain-too-deep-through-type-argument` | rejects | 128 nested `W`s under `Deep`: E0254 depth; `Above = Deep`, `E = W<Deep>` and `Before` (declared first, leading into `Deep`) silent; uses silent |
| `check/0107-refinement-repeated-generic-level` | accepts | `P<P<P<Int>>>`, `P<List<R>>` (recursion off the head), and `Edge` with 127 nested `W`s (128 levels) are rooted |
| `test/0072-refinement-chain-128-levels-forall` | accepts | `forall` over `S127` of a 128-level `String` chain meets every level (`S1`, `S2` narrow it, 125 levels down) |
| `test/0073-refinement-chain-128-levels-data` | accepts | `Key = new S127` with `impl Ord` as a `Map` key: law tests run and pass |

## Review

- spec-reviewer (design, bb050b98): fix-then-ship — 1 BLOCKER, 3 MAJOR fixed in the note and cases; use-site nesting deferred (#520), recorded as narrower than DOC-SPEC 12
- spec-reviewer (review, 75504ec3): fix-then-ship — 2 MAJOR, 3 MINOR fixed in 901a4c04, 9c98f7bf
- rust-reviewer (review, 75504ec3): fix-then-ship — 2 MAJOR, 3 MINOR fixed in 901a4c04
- rust-reviewer (round 2, abed6b19): ship
- spec-reviewer (round 2, abed6b19): fix-then-ship — 1 MAJOR (E0251 skip rule for lead-ins) fixed: only cycle members skip E0251
