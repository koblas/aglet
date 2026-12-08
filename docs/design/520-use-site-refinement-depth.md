# 520: A type written at a use reports a refinement chain past 128 levels

**Implements:** DOC-SPEC 12 (refinement chains at most 128 levels deep, E0254). **Amends:**
decision SR-G2g (new row SR-G2h). **Status:** built

## Scope

A type expression written anywhere but a refinement declaration's base (a parameter, a
return type, a `let` annotation, a field, a type argument, an `impl … for` slot) whose chain
of refinement bases, with each level's type arguments put in, is deeper than 128 levels is
E0254, once, at the smallest such type expression. Its uses say nothing. Today design 498
reports E0254 only at declarations; at a use, `W<W<…<Int>…>>` with 129 `W`s lowers with an
`Unknown` leaf and is silent, an INV-11 hole (#520).

Left out: the 1024-type size limit of DOC-SPEC 12 at a use. It concerns a refinement's base
type, which a declaration's walk already checks (IV-22j); a type written at a use has no base
of its own. Type nesting that is not a refinement chain (`List<List<…>>`, 129 deep) is not
E0254 and stays as it is.

## Design

**Lowering counts refinement levels, not syntax (agl-check, `types/env.rs`).** `lower_at`
gives up past syntactic depth `ty::MAX_DEPTH` = 128, so a legal 128-level chain over a
generic root (`W`¹²⁸`<List<Int>>`) loses its root's arguments, and a 129-level chain lowers to
128 levels over `Unknown` (with a `ParenType` in it, to fewer still). Both are silent today.
`lower_at` gets its own cap, `MAX_WRITTEN_DEPTH = 256`, the parser's nesting limit
(`agl-syntax` `parser::region::MAX_DEPTH`): a written type always lowers whole, and the
recursion stays bounded. Deeper `Ty`s already arise by inference; walks capped at `MAX_DEPTH`
keep giving their permissive answer past it.

**Detection: a new pass, `types/deep_uses.rs`.** It runs once in `lib.rs` right after
`refine_decl::check` has filled `env.cyclic` and `env.bad_bounds`, before `env.mismatched`,
`type_bounds` and the type pass. It walks every unit's tree in post-order (children before
parents), with type parameters in scope as `kinds::check_file` tracks them, and looks at each
`PathType` node `n`:

1. `t = env.lower(sc, n)`. `n` is *too deep* when `Env::too_deep(&t)`: `t`'s chain, walked by
   `Env::levels`, runs all 129 items without meeting a level in `cyclic`, a level that is its
   own base, or a repeated level, and the last item still has a refinement base. (`meets_cycle`
   is not used: it is true for cycles too, reported elsewhere.)
2. Skip `n` when it is on the *spine* of a declaration in `cyclic`: the declaration's E0254
   explains it. The spine is decided from the syntax tree, not by comparing types (a type
   list would stop at 129 levels, and would go stale as the set fills): the declaration's
   base node is on it, and so is the type argument at index `Env::spine_arg(d)` of a spine
   `PathType` naming refinement declaration `d`, looking through `ParenType`.
   `spine_arg(d)` is the index of the parameter of `d` that `d`'s chain, walked in its own
   parameters (`levels` of its lowered base, bounded), ends at as a bare parameter, or none
   (`W<T> = T` and `V<T> = W<T>` give 0, `Fst<A, B> = A` gives 0, `L<T> = List<T>` none).
   A node off the spine is a separate cause and is reported
   (`type Z = Fst<X, W`¹²⁹`<Int>> in ..`, `X` on a cycle).
3. Otherwise report E0254 at `n` and add `n` to `Env::deep_uses: RefCell<HashSet<(usize,
   u32)>>`. `lower_at` returns `Ty::Unknown` for a `PathType` node in the set.

Post-order with the set filled as it goes gives one report per cause: for 130 nested `W`s the
inner 129 is reported, and the outer node then lowers to `W<Unknown>`, which is not too deep.
For `Fst<W`¹²⁸`<Int>, W`¹²⁹`<Int>>` (`type Fst<A, B> = A in ..`) the second argument is
reported, and the outer node, `Fst` over 128 `W`s, is still 129 levels and is reported too:
two causes.

**After the pass.** Every later lowering (signatures, fields, annotations, `declared_base` of
a rooted declaration whose base holds such a type, other files' uses) sees `Unknown`, so no
E0200, E0240, E0700 or E0710 follows from the type. Lowering inside `refine_decl::check`
comes before the set exists and is unchanged, so design 498's reports do not move.
`env.index_impls()` runs before `refine_decl` and keeps an `impl … for` target as lowered
then; with the new cap that is the whole too-deep type, on which `meets_cycle` is true, so
the impl is inert, as for a declaration with no root.

**Cost.** One `lower` and one `levels` walk per `PathType` node, each bounded by 129 levels
and `MAX_BASE_NODES`; the 128-level case is about 128 × 128 substitutions. The set lookup in
`lower_at` is one hash probe.

## Errors and recovery

E0254 only, at the span of the reported type expression, message: "this type's chain of
refinement bases, with each level's type arguments put in, is more than 128 levels deep: a
chain of refinement bases may be at most 128 levels deep". The written type is then
`Unknown`: nothing at its uses, nothing at types built on it. A declaration whose base holds
an off-spine deep type keeps its other, independent diagnostics. The pass never panics:
every walk is bounded by 129 levels and `MAX_BASE_NODES`, and the tree walk by the node
count. Type nesting that is not a refinement chain (`List`¹²⁹`<Int>`) is not E0254.

## Spec gaps

- **Where a use-site report goes** (SR-G2h, supersedes SR-G2g's "narrower than DOC-SPEC 12"
  clause). DOC-SPEC 12 makes such a chain E0254 but does not say where a type written at a
  use reports it. Reading: once per cause, at the smallest written type expression whose
  chain passes 128 levels once the expressions inside it already reported are `Unknown`;
  enclosing types and uses are silent (SR-G4). Inside a rootless declaration's base, a node on
  that declaration's own chain is explained by its E0254; one off it is reported. SR-G2g's
  row gets a pointer to SR-G2h at the end of its "narrower" clause.

## Conformance plan

`W`ⁿ is `n` nested `W`, with `type W<T> = T in ..`; `V<T> = W<T> in ..` adds two levels per
level of syntax; `Fst<A, B> = A in ..`.

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/1339-refinement-chain-too-deep-at-use` | rejects | `W`¹²⁹ as a parameter, a return type, a `let` annotation, a turbofish argument, a field, a fn-type parameter, an interface method's parameter and an `impl … for` slot: one E0254 each, nothing at their uses; `W`¹³⁰: one, at the inner 129; `W<V`⁶⁴`<Int>>`: one; `Fst<W`¹²⁸`<Int>, W`¹²⁹`<Int>>`: two; `W`¹²⁸`<Int>` and `W`¹²⁸`<List<Int>>` returned as `String` / `List<String>`: E0200 each; `List`¹²⁹`<Int>`: no E0254 |
| `check/1340-refinement-chain-too-deep-in-declaration-base` | rejects | `type D = W`¹²⁹`<Int> in ..` and `type D2 = W<W`¹²⁹`<Int>> in ..`: design 498's E0254 alone; `type D3 = Fst<Int, W`¹²⁹`<Int>> in 0..=3`: E0254 at the argument, and its use `fn g(d: D3) -> String { d }` keeps E0200; `type X = W<X> in 1..=2` with `type Z = Fst<X, W`¹²⁹`<Int>> in ..`, and `type Y = Fst<Y, W`¹²⁹`<Int>> in ..`: the cycle's E0254 and one at the off-chain argument; `type DV = V`²⁰⁰`<Int> in ..` (400 levels): design 498's E0254 alone; `type Y2 = V`⁶⁵`<Fst<Int, W`¹²⁹`<Int>>> in ..` (130 levels): two, `Y2`'s and the off-chain argument's |
| `check/1341-refinement-chain-too-deep-at-use-other-file` | rejects | `W`¹²⁹ in a function's signature in one file, called from another: one E0254, nothing at the call |
| unit test `a_written_chain_too_deep_is_reported_once_per_type` (`lib.rs`) | rejects | parentheses, which `agl fmt` drops from a case: `W<(W`¹²⁸`<Int>)>` at a use gives one E0254; `type D = W<(W`¹²⁹`<Int>)> in ..` gives the declaration's alone |
| `check/0114-refinement-chain-128-levels-at-use` | accepts | `W`¹²⁸`<Int>`, `V`⁶⁴`<Int>`, `W<V`⁶³`<Int>>` used as `Int`; `W`¹²⁸`<List<Int>>` used as `List<Int>`: clean |

## Review

- spec-reviewer (design, a40b138a): fix-then-ship — 5 MAJOR, 2 MINOR fixed in 43e22738
- spec-reviewer (design round 2, 43e22738): fix-then-ship — 2 MAJOR (spine by types) fixed: spine decided from syntax
- spec-reviewer (review, f11fe735): fix-then-ship — 1 BLOCKER (`Self` in the pass), 1 MAJOR (E0422 cascade) fixed in 4cd260e4/cd333d76; 1 MAJOR deferred (#546, inferred chains); 1 MINOR (SR-G2h wording) fixed
- rust-reviewer (review, f11fe735): fix-then-ship — 3 MAJOR fixed in 4cd260e4 (bound_memo test, dead branch, E0422 shared); 2 MINOR fixed (spine_arg memo, shared depth constant), 1 MINOR deferred (#547)
- spec-reviewer (review round 2, ea130ad4): fix-then-ship — 1 MAJOR (E0422 early return too broad, from the first fix pass) fixed in 75a91812, pinned by `check/1365-…`, `check/1366-…`, decision SR-G2j
- rust-reviewer (review round 2, ea130ad4): ship

Deferred: #546 (a chain past 128 levels built by inference), #547 (quadratic lowering in the pass).
