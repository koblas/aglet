# 456: refinement chain follow-ups

**Implements:** DOC-SPEC 12 (refinements), DOC-SPEC 6 (interface dispatch), DOC-SPEC 14 (formatter).
**Pitfalls:** IMP-* none new. **Status:** built

## Scope

Three follow-ups to design 445, one slice:

- **#456 (SR-G2d).** Bounds of an unlisted refinement form are typed at the base's root for any
  root, not only a primitive: `type L1 = List<Int> in [1]..=["a"]` is E0200 at `["a"]`, and the
  declaration is bad (IV-19), so a use of `L1` is silent.
- **#461 (IV-22b).** An interface impl of any level of a refinement chain is found: `g(w)` with
  `g<T: Named>`, `w: LongWord`, `impl Named for Word` (two and three levels) runs.
- **#462.** (1) `agl fmt` writes `false ..=true`; it must write `false..=true`. (2) One E0231 for
  `impl Show for Word` in a package with a `_test.agl` file.

Out of scope: dispatch for union members, laws (`lower/laws.rs`), E0210 (`lower/body.rs`).
Changed outside the slice: **none expected**. A blessed diff in any other case is a bug.

## Design

**#456.** `refine_decl::Untyped::root` becomes a `Ty` (was `Prim`). `unlisted_bounds` takes the
root as it is: `want = if len { Ty::Prim(Int) } else { root.clone() }`. It still returns early,
leaving bounds unread, when the root is `Ty::Unknown` (a cyclic or broken chain, which has its own
E0254 or E0700/E0710, decision IV-9) or holds an error type, and when it mentions a type parameter of the
declaration (`type Short<T> = List<T> in …`): those stay unread as today, deferred to #477. `bound_types.rs` sets
`ann: Some(b.root.clone())`. A `len` bound over any root stays at `Int`, with `len_fault` as today.

**#461, checker.** `Env::impl_for` walks the chain: `t`, then `refinement_base` repeatedly, trying
`here` at each level, stopping at the first hit, at a level whose base is itself, or at `MAX_DEPTH`
(the cap `root` and `method_of` use), so a cyclic chain returns `None`. Callers (`lower/mono.rs`,
`lower/laws.rs`, `types/consts.rs`, `infer/reach.rs`, `infer/member.rs` ×3) all ask "does `t`
implement `iface`", for which every level counts (IV-22: a refined value is its base). This fixes
`Named.name(w)` (E0240 from `member.rs:2300` today). An interface a refinement does not take
(a member returning `Self`, DOC-SPEC 12) stays E0240 at every depth: the `refinement_lacks` guard
in `implements` runs before `impl_for`; callers that skip that guard (`reach.rs`, `consts.rs`,
mono) only see programs that passed it.

**#461, constant evaluation.** `consts::dispatched` fits the impl target at `t` and
`refinement_base(t)` only; it walks the chain the same way, so a constant that dispatches through a
two-level chain finds its cycle (E0260) instead of the formatter's internal error. E0231
over-base reporting goes through `judge_base`/`refined_base_of`, not `impl_for`, so it cannot
double-report.

**#461, lowering.** `mono::through_impl` fits the impl's target against `t`, then against each
chain level in turn (same walk and cap), instead of jumping to `root(t)`. The first level that fits
binds the impl's parameters. A chain with no fitting level keeps the internal error.

**Fix pass.** `bounds::implements` walks `Env::levels` as `impl_for` does (it recursed uncapped
before, and gave up silently past 16 levels), so the checker and dispatch agree at every depth;
a chain deeper than 128 levels is E0254 at the base of the declaration past the limit, and nothing follows it (ruling #482, IV-22d). `refined_base_of` returns none past a cycle, and
`I.m(x)` skips E0240 when the chain meets one (`Env::meets_cycle`), so a cycle reports E0254 only.
`I.m(x)` on a refinement whose impl is found records the receiver's own type for dispatch.
`w.name()` into a generic base impl (`impl<T> Named for List<T>`) is #479.

**#462 (1).** `agl-syntax/src/fmt/build.rs`: a space goes before `..`/`..=` after a keyword only
when that keyword does not end an operand (`!ends_operand(prev)`), so `true`, `false`, `self`,
`Self` and `todo` take none, as they take none before any other binary operator. No `.agl` in the
repo has the spaced form today.

**#462 (2).** Not reproduced on `8b6cdee4`, through the CLI or the conformance harness: one E0231.
`check/1294` pins one diagnostic with a test file present. If the builder finds the double, it
fixes the source (one root cause, one diagnostic).

## Errors and recovery

E0200 at each ill-typed bound of an unlisted form over a non-primitive root; the declaration is bad,
so no E0700 at its uses (IV-19). E0240 when no level of a chain implements a bound (unchanged code,
pinned through a three-level chain). E0010 for the spaced `false ..= true`. No new codes.

## Spec gaps

- **SR-G2d** (extends SR-G2c): an unlisted form's `in` bounds are typed at the root, whatever its
  kind; a root with no type (a cycle) leaves them unread. DOC-SPEC 12 says a refined value is its
  base; a bound is such a value.
- **IV-22b** (extends IV-22): an impl of any level of the chain is the refinement's, for bounds and
  dispatch alike; the nearest level wins.
- **F-31**: canonical spacing before `..`/`..=` after `true`/`false`/`self`/`Self`/`todo`
  is none. DOC-SPEC 14 makes canonical form a function of tokens and leaves spacing to the tool;
  this matches how those keywords sit before every other operator. Recorded as **F-31**. A file the formatter wrote as
  `false ..=true` now gets E0010 with a safe fix; none exists in the repo. That is a breaking change
  under `.claude/rules/git.md`: the title takes `!` and a `BREAKING CHANGE:` footer. `len ..=64`
  and `(0, 0)..= (1, 1)` spacing are #478.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0094-unlisted-bounds-non-primitive-root` | accepts | `List<Int> in [1]..=[2]`, `Option<Int> in None..=Some(3)`, an `in` over a `List<Int> len` chain: no diagnostic |
| `check/1293-unlisted-bounds-non-primitive-root` | rejects | E0200 at `"a"` in `["a"]`, at `"b"` in `Some("b")`, at `"z"` through a chain; use of bad `L1` silent; cyclic `C1`/`C2` only E0254 |
| `test/0068-chained-refinement-base-impl` | accepts | `g(w)` with `impl Named for Word` at two and three levels; direct `w.name()`; impls on a middle level reached by forced `I.m(x)` and `g(w)` |
| `check/1295-chained-refinement-bound-unmet` | rejects | E0240 for `g(w)`, `w: L3`, no level implementing `Named`; E0240 for `h(w)` with `Mk` (member returns `Self`) implemented by `Word`, three levels up |
| `check/0102-chained-refinement-interface-call` | accepts | forced `Named.name(w)` / `Titled.name(w)` (both declare `name`) at two and three levels, in a body and in a constant's evaluation; the unforced spelling is #480 |
| `check/1297-refinement-cycle-impl` | rejects | an impl on a cyclic chain, and calls through it: one E0254 per cycle, no E0231 or E0240 |
| `check/1298-refinement-chain-past-depth-cap` | rejects | 129-level chain: one E0254 at `T127` in `type T128 = T127 …`, nothing at uses of `T128`/`T129`, none for `T127` (ruling #482) (checker and dispatch share the depth cap) |
| `check/1296-chained-refinement-const-cycle` | rejects | E0260 at `list_cap`, a constant dispatching through `Fewer` → `Few` → `List<ListBox>` |
| `fmt/0033-keyword-literal-range` | accepts | `false..=true` stays |
| `fmt/1058-keyword-literal-range-spaced` | rejects | `false ..= true` becomes `false..=true` |
| `check/1294-refinement-impl-with-test-file` | rejects | one E0231 for `impl Show for Word` with a `_test.agl` present |

## Review

- spec-reviewer (design, 3d917eaa): fix-then-ship — 3 MAJOR fixed in the note (consts `dispatched` walk + check/1296; `I.m(x)` and const-eval case check/0102; generic root decided, #477), 3 MINOR: breaking title + F-31 taken, `Self`-member case added to 1295, `len`/paren spacing deferred (#478)
- spec-reviewer (review, 0cbdb7ce): fix-then-ship — 1 BLOCKER (0102 pinned the unforced `I.m(x)`; gap #480) and 2 MAJOR (cycle E0231 cascade; generic base impl #479) fixed or deferred in 72d6c560; 2 MINOR fixed
- rust-reviewer (review, 0cbdb7ce): fix-then-ship — 4 MAJOR (depth cap mismatch with `implements`; no runtime case for `I.m(x)` dispatch; cycle E0240 cascade; generic base impl #479) fixed or deferred in 72d6c560; 2 MINOR fixed
- spec-reviewer (round 2, 72d6c560): ship — depth cap noted, ruling #482
- rust-reviewer (round 2, 72d6c560): fix-then-ship — 1 MAJOR (self-base cycle E0231 cascade) fixed in the final commit, pinned in check/1297
