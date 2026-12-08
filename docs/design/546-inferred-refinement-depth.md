# 546: Inferred refinement chain past 128 levels

**Implements:** DOC-SPEC 12 (refinement chains at most 128 levels, E0254, named
`type-refinement-chain-excessive`), DOC-SPEC 5 (types inferred inside a body). **Pitfalls:** one
diagnostic per root cause (front-end contract). **Status:** built

## Scope

Design 520 (SR-G2h) reports a chain past 128 levels in a type *written* at a use. This slice
reports one that is *built by inference*: `wrap<T>(x: T) -> W<T>` applied 129 times. Today every
route below is silent, and the binding then fits any expected type, because the `ty::MAX_DEPTH`
walks give up and answer "unknown" (`conformance/check/1426-…`, red):

- free calls (`wrap(a128)`), and function values (`Some(a128).map(wrap)`);
- generic method calls (`t.wrap(a128)`);
- a chain inside a type argument (`opt(a128)`, a generic call returning `Option<W<T>>`). `W.of` on a generic refinement is `Unknown` under VA-9, so that route cannot form a chain;
- a generic field read (`boxed(a128).v`, with `type Box<T> = { v: W<T> }`): no call adds the
  129th level here;
- a pattern binding (`Held(v)` with `Held(v: W<T>)`);
- an argument whose type the call decides later (`takes(None, a128)`, `apply(fn(y) { 0 }, a128)`).

Out of scope:
- a plain (non-refinement) nest past 128 levels. It hides a mismatch below the limit (`same(a129,
  y: b129)` with `Option`s of `Int` and of `String`), but DOC-SPEC has no code for it: ruling #566.
- #547 (cost of the written-type pass). This slice only makes `deep_uses::MESSAGE` `pub(crate)`.
  The walk #547 is about is unchanged, so #547 stays open.

## Design

**Site 1: where every expression's type is recorded.** `Walk` in `infer.rs` records each
expression's type in one place (`node_ty_at` / `node_tys`, at the end of the per-node typing,
~2283). Arguments are unified before their call node closes (post-order), so the call's result
variables are decided by then. A check placed there covers calls, method calls, constructors,
field reads and function values (`map(wrap)`), with no code per route. It does not go in
`sig_value`/`ctor_value`, where the result is still `W<?T>`, one level deep.

**Site 2: a call's arguments, once the call has decided its variables.** `takes(None, a128)` and
`apply(fn(y) { 0 }, a128)` record `None` and the lambda while `?T` is unbound. The call's result
is `Int`, so site 1 never sees the chain. Right after `close_call_site` (the `ArgList` arm), each
argument and the receiver is judged again with the same test. A hit is reported at that
argument, and its recorded entry in `node_tys` becomes `Unknown`. A call's own parameter types are
the only route by which a later decision adds levels to an expression already typed. Joins
(`if`, `match`) and assignments unify types that already exist, so they add none.

**Site 3: pattern bindings.** `match held(a128) { Held(v) => … }` binds `v` to `W<W^128>`. Each
read of `v` would hit site 1 separately. Instead, the binding is judged where the pattern gives
it its type. It is reported once at the name in the pattern, and the binding's type becomes
`Unknown`, so its reads are quiet.

**The test: `deep_chain(&ty) -> bool`.** It walks the type lazily through `self.tab.walk` /
`shallow`, never through `resolve`. `resolve` stops at `MAX_DEPTH` counted from the top of the
whole type, so `Option<W^129<Int>>` would resolve to 128 `W`s and be missed. The walk:
- visits every sub-term (named arguments, tuple members, function parameters and result, union
  members), at any depth below the top, with an explicit stack rather than recursion. A plain
  wrapper above a chain does not hide it, however deep it sits;
- for each refinement-headed sub-term, counts its chain with `Env::too_deep`'s level walk, taking
  each level's `shallow` form. A variant of `too_deep` (or a callback parameter) lets the level
  step go through the table.

Memo `deep_rooted: HashMap<Ty, usize>` is a new `Walk` field. It records a level only when its
chain ends at a root with no unbound variable. A chain that ends at `?T` is not memoised, because
`?T` may be decided later.

**One per cause.** A reported expression's type becomes `Unknown` before it is matched against
`expect` and recorded, and its node goes into `deep_unknown`. **A call whose argument or receiver
is in `deep_unknown` is not judged itself.** Its type becomes `Unknown` silently and the call joins
`deep_unknown`, so the silence carries up through `unw(unw(wrap(a128)))` and through parentheses.
Likewise any expression whose own type is deep and which holds one already in `deep_unknown` (a
list or tuple element, an `if` or `match` arm, a block's tail) is `Unknown` with no report, and
joins the set.
This is needed even for site-1 hits: the call's expected parameter type (`W<?T>`) is unified into
the argument while the argument is typed, so `?T` is bound to the 128-level chain before the
argument turns `Unknown` (`Held(wrap(a128))`, `Box(wrap(a128))`, `unw(wrap(a128))`).

It can hide an independent cause. `pair(wrap(a128), a128)` is 129 levels in its `W<U>` part through
`y` alone, and `takes4(None, a128, a128)` is 129 levels through `c`. Telling the causes apart would
mean instantiating the callee again without the reported argument. The hidden cause shows once the
first is fixed. Recorded in SR-G2i, pinned by `pair_two` and `later_then_result`.

A `deep_unknown` argument counts as an error for DI-5b (`feed_mismatched_args`). It quiets
`type-annotation-missing` / E0210 only for what that argument feeds. `two(wrap(a128))`, with
`two<T, U>(x: W<T>) -> Option<U>`, keeps its E0210 for `U`.

**Field reads of one binding.** `d.v` read twice, with `d` bound to `boxed(a128)`, is one cause.
The first read reports, and later reads of the same binding's same field are `Unknown` with no
report. The key is the local the receiver names plus the member. A receiver that is not a plain
name is its own expression each time.

**Compound patterns.** A `let`, `match` or `for` whose pattern is a tuple or constructor pattern
takes the value's type unresolved. `resolve` and `settle` would cut it at `MAX_DEPTH` from the
top, so `(0, held(a128))`'s binding would arrive with 128 levels.

There is no suppression by type value: `let x = wrap(a128)` and `let y = wrap(a128)` are two
causes, and each gets its E0254 (as SR-G2h does for written types).

**No debug assertion.** The #546 plan asks for an assertion that the `MAX_DEPTH` answers are
unreachable. They are still reached by plain nests past 128, and by a legal 128-level chain one
plain level down (`match (0, a128)`), both #566. An assertion would fire on legal input. The boundary pair stands in for it: `boundary` in 1426 (128 levels against `String`,
E0200) and `calls` in 1426 (129 levels, E0254).

**Closure parameters.** A deferred closure's parameter that is already too deep when the closure
opens is bound `Unknown` with no report. The closure's site-2 E0254 covers it, so its reads are
quiet (`check/1427`).

**Where it lives.** `crates/agl-check/src/types/infer/deep_chain.rs`. `Env::too_deep` becomes
`too_deep_by` with a step callback, and the written-type pass calls it with the identity step.

**Cost.** One lazy walk per expression, which allocates nothing for a leaf. `Env::names_refinement`
skips the chain walk at a head that is not a refinement. Best of 3, base to after:
- `conformance/examples`: 0.35 s to 0.35 s.
- A plain 2000-deep `Option` nest: 1.87 s to 1.87 s.
- All check cases: 12.7 s to 14.1 s.
- 1426: 2.44 s to 2.99 s, and 0126: 1.80 s to 2.76 s. Both grew in the fix pass.

The memo hashes whole settled types, so the check is quadratic in chain depth. Deferred to #572,
next to #547.

## Errors and recovery

- `type-refinement-chain-excessive` (E0254), once per cause, with `deep_uses::MESSAGE` (made
  `pub(crate)`). It is reported at the smallest expression or pattern binding whose type holds a
  chain past 128 levels, with the variables decided by its own typing or by the call it is an
  argument of.
- After it: the expression or binding is `Ty::Unknown`. Its `let`, later uses, a call built on it
  (`wrap(a129)`) and a `return` against `String` report nothing: `Unknown` fits.
- Must not emit: E0200 at the `return`s of `calls`, `mapped` and `field`; E0210 at a
  binding; a second E0254 at `wrap(a129)`, at `z`, at the `map` call, or at a read of `v`.
- `docs/diagnostic-names.md` lists the new site under `type-refinement-chain-excessive`.

## Spec gaps

- **SR-G2i (amends SR-G2h's "A chain built by inference, not written, is not covered").**
  - DOC-SPEC 12 does not tell written types from inferred ones, so an inferred chain past 128
    levels is E0254.
  - It is reported at the smallest expression or pattern binding whose type, once its own typing
    and the call it is an argument of have decided its variables, holds the chain past 128 levels
    at any depth inside it.
  - A closure parameter already too deep when the closure opens is explained by the closure's own
    report.
  - That expression or binding is then unknown.
  - A call one of whose arguments or receiver the check made unknown is not judged itself: it is
    unknown too, even when another argument alone makes it too deep.
  - Repeated reads of one binding's field report once.
  - Separate expressions are separate causes.
  - Keeps one diagnostic per root cause (INV-11) and SR-G2h's shape.
- **Size limit (1024 types, IV-22j) at inferred types: not checked, by design.** IV-22j says "a
  use's type arguments scale the limit by the widest argument, so a use of a declaration within the
  limit is never cut off". An inferred type is a use.
- **Plain type nest past 128:** ruling #566. Not built, because a new code is not reversible.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/1426-refinement-chain-too-deep-inferred` | rejects | E0254 once each, and nothing else, at: the 129th `wrap` call (`calls`); the 129th method call (`methods`); `wrap` in `map(wrap)`, not the `map` call (`mapped`); `b.v` (`field`); `v` in the pattern (`pattern`); `None` (`later_arg`); the lambda (`later_lambda`); each of the two calls in `twice`; `wrap(a128)` only, not the `pair` call (`pair_two`); `wrap(a128)` under `Held(…)`, `Box(…)`, `unw(…)` and `unw(unw(…))`, the receiver `mkcell()`, the first of two `d.v` reads, and `wrap(a128)` under `two(…)` with E0210 kept for `U` (`parents`); each `wrap(a128)` inside a list, a tuple, `if` arms and `match` arms, not the literal, the join or the call (`containers`); `None` only, not the `takes4` call (`later_then_result`). Also E0200 at `boundary`'s `return` (128 levels) |
| `check/0126-refinement-chain-128-levels-inferred` | accepts | each route above at exactly 128 levels: no diagnostic, and the refined value is accepted as `Int`. Its `containers` drops the `if`/`match` forms: those are rejected at any depth under a `W<?T>` expectation, a separate bug (#582) |
| `check/1427-refinement-chain-too-deep-inferred-nested` | rejects | E0254 at `v` in a nested pattern `Some(Held(v))`; at `opt(a128)` (`Option<W<…>>`, a chain inside a type argument); at a deferred closure, not at its parameter's reads; at `v`, `u` and `w` bound under a tuple pattern by `match`, `let` and `for`; at a closure with a tuple parameter; at `errs(a128)` (a chain in an error union) |
| `check/0127-refinement-chain-128-levels-inferred-nested` | accepts | the same three at 128 levels |

## Review

- spec-reviewer (design, 4f0c2726): fix-then-ship — 4 MAJOR fixed in 2e8b7a20 (lazy walk not `resolve`, argument re-judging, no suppression by value, cases), 2 MINOR fixed (#566 retitled, diagnostic-names site)
- spec-reviewer (design round 2, 2e8b7a20): fix-then-ship — 1 MAJOR fixed in 0666c3a7 (silencing narrowed to site-2 calls, `pair_two` and `later_then_result` pin it)
- spec-reviewer (review, f47e401d): fix-then-ship — 1 BLOCKER (call judged after a site-1 argument), 2 MAJOR (tuple pattern cut by `resolve`, repeated field reads), 2 MINOR fixed in f4565487/0cf8ddc1; the same route through `for` fixed in the next commit; the MINOR on the debug-assertion wording folded into #566
- rust-reviewer (review, f47e401d): fix-then-ship — 3 MAJOR (untested receiver, tuple-parameter closure, union arm) and 3 MINOR fixed in f4565487/0cf8ddc1; plain-nest slowdown fixed (`names_refinement`)
- spec-reviewer (review round 2, ec9bba9e): fix-then-ship — 1 BLOCKER (list, tuple, `if` and `match` parents of a reported part reported again) fixed in the next commit (`containers` in 1426); accepting `if`/`match` twin blocked by a separate join bug, deferred (#582)
- rust-reviewer (review round 2, ec9bba9e): ship
