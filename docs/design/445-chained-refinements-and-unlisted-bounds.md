# 445: chained-refinement members, an unsettled `t.forall`, unlisted-form bounds, limit overflow

**Implements:** DOC-SPEC 4 (subtyping), 6 (type arguments, E0210), 12 (refinements), 13
(`t.forall`). **Pitfalls:** none; hard rule: one diagnostic per root cause. **Status:** built

Closes #445 (IN-R1), #446 (SR-G2c), #447 (MF-D1).

## Scope

1. **Members through a chain of refinements (#445.1).** `type Word = String matching "[a-z]+"`,
   `type LongWord = Word len 30..=40`: `w.len()` on `w: LongWord` types but lowers as not built
   (`lower/body.rs` member fallthrough, citing closed #149/#263). DOC-SPEC 12: "A refinement's
   base may itself be a refinement". `Env::method_of` (`types/env.rs`) and the E0199 decision in
   `infer/member.rs` `no_member` (~860, ~903) look one base down only; both walk the whole
   chain. Today `w.nope()` on a `LongWord` reports nothing at all. `test/0065-forall-more-types` drops its
   `let s: String = w` workaround.
2. **`t.forall` with `T` undecided (#445.2).** `t.forall(fn(each, x) { each.equal(x, want: x) })`
   checks clean, then fails at run time as "not built … has not settled (#445)". DOC-SPEC 6: type
   arguments "are inferred from the arguments and the expected type, and written out … when
   neither decides (E0210)". The checker reports E0210 at the `t.forall` callee when `T` is still
   undecided once the enclosing body is inferred (after literal defaulting, T-4). Only
   `t.forall`: other undecided type arguments (`json.decode(s)`, `g(fn(x) { 1 })`) are #455. The lowering's not-built path stays as an
   internal-error guard (it can no longer be reached from checked input) and cites no issue.
3. **Bounds of an unlisted form (#446).** A form DOC-SPEC 12's table does not list at the base
   (`in` on a `String`, `len` on a number; decision IV-9) proves nothing, and today its bounds are
   not read: `type S1 = String in "a"..=h()` with `h() -> Int` reports nothing, and `"a"..=5` too.
   Its bounds are now typed: an `in` bound is a value of the base, typed at the base's root; a
   `len` bound is a length, typed at `Int`. An error there (E0200) makes the declaration bad
   (IV-19), so its uses get no E0700.
4. **A `[bootstrap.limits]` value past `u64` (#447).** `heap_mib = 99999999999999999999` says
   "must be a positive integer"; it says "is too large" instead.

Out of scope: `impl_for`'s one-level base walk (interface impls of a chain's deeper base): #461. E0210 at other undecided type arguments: #455. Bounds of an unlisted form whose
root is not a primitive (`List<Int> in [1]..=["a"]`) stay unread: #456 (this slice keeps
`Untyped::root` a `Prim`).

## Design

- **`Env::method_of`** loops `refinement_base` until a level answers or the chain ends. A chain
  that meets a cycle (`self.cyclic`, as `root` tests it) answers `Found::Nothing` and the member
  site reports nothing more: the cycle's E0254 is the one diagnostic. Capped by `MAX_DEPTH`. No
  change in lowering: the call records the same `StdFact` facts a one-level refinement does.
- **`no_member`** (`infer/member.rs`) judges "closed" at the chain's `root` instead of one base
  down, so a member no level has is one E0199; a cyclic chain (root `Unknown`) is silent.
- **E0210 at `t.forall`.** Infer records each `t.forall` call whose `T` came from fresh
  variables (no written `<T>`). At the end of the body, if `T` resolves to something with an
  undecided part (checked after literal defaulting, so `each.equal(x, want: 3)` decides `Int`),
  report E0210 at the callee: "cannot infer the type `t.forall` generates: write it, as in
  `t.forall<Int>(…)`". `T` then becomes `Unknown`. One per root cause: no report when an E0210
  already lies inside the call's span (a `let y = x` under T-9, or `x.len()`'s undecided receiver
  at `member.rs` ~2156). A `T` that is a type parameter of the enclosing function is decided (monomorphised
  at lowering, as today). No fix: the type is not known.
- **`refine_decl::bounds`.** When `bound_root` gives no listed form, every bound of the range
  (literal or not) goes to `Untyped` with `root` = the base's root primitive for `in`, `Int` for
  `len`; no folding, no range `judge` (the form proves nothing). A literal `len` bound still gets
  the checks that need no base (`len_fault`: negative, larger than any length → E0201), as case
  1130 keeps them on rootless chains. The
  existing type pass (`infer/bound_types.rs`) types them and marks the declaration bad on error.
  A root that is not a `Prim` leaves the bounds unread, as now.
- **`manifest.rs`** limits: keep `from_str_radix`'s error; on `IntErrorKind::PosOverflow` push
  "`[bootstrap.limits] {name}` is too large" at the same span; other failures and `0` keep "must be
  a positive integer". Unit test in `bad_bootstrap_limits_are_refused` checks the message.

## Errors and recovery

- E0199 on a member no level of the chain has: unchanged message, one report.
- E0210 at `t.forall`: one per call, none when an E0210 inside the call already covers it.
- A member on a cyclic chain: nothing beyond the cycle's E0254.
- E0200 at an unlisted-form bound: one per bad bound; the declaration is bad, so no E0700 at its
  uses and no E0200 cascade at them (IV-19).
- E0940 "is too large": one per key, same span as today.

## Spec gaps

- **T-9c (new; T-9 and T-16 rows get a pointer to it).** T-9 limits E0210 to an unannotated
  `let`. `t.forall`'s `T` is a type argument DOC-SPEC 6 says is written when nothing decides it
  (its example `t.forall<(Money, Percent)>`), and the generator needs it before the body runs, so
  E0210 reaches it. Reported at the callee, not at the closure parameter as DOC-SPEC 5
  "Closures" does for a parameter with no expected type: here the expected type exists (`T`), and
  the fix the user writes is the type argument. Other calls: #455.
- **SR-G2c (new).** An unlisted form's bounds are typed at the base's root primitive (`in`) or
  `Int` (`len`), not judged against ranges; a literal `len` bound keeps `len_fault`. Extends SR-G2b
  past the listed forms. IV-9 still makes a use of a good declaration E0700. A non-primitive
  root: #456.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `test/0067-chained-refinement-members` | accepts | std members `w.len()`, `w.starts_with(…)` on a `LongWord`, in a body and under `t.forall<LongWord>`; `t.forall(fn(each, x: Int) …)` decided by the closure's annotation |
| `test/0065-forall-more-types` | accepts (updated) | workaround dropped: `w.len()` on `LongWord` |
| `check/1287-chained-refinement-no-member` | rejects | E0199 for a member no level of a two-level chain has (today: no diagnostic at all); a member call on a cyclic chain gets only E0254 |
| `check/1288-forall-type-not-inferred` | rejects | E0210 at `t.forall` with nothing deciding `T`; a `let y = x` in the closure gives one E0210 (the `let`'s), and `x.len()` one (the receiver's) |
| `check/0093-forall-type-decided` | accepts | `t.forall(fn(each, x) { each.equal(x, want: 3) })`: `T` decided by literal defaulting; `t.forall<Int>` written |
| `check/0092-unlisted-refinement-bounds` | accepts | `String in "a"..="m"`, `Int len 1..=3`, `String in "a"..=k()` with `k() -> String`: no diagnostic at the declarations |
| `check/1289-unlisted-refinement-bound-types` | rejects | E0200 at `"a"..=h()` (`h() -> Int`), at `"a"..=5`, at `Int len "a"..=3`; E0201 at `Int len -1..=3`; a use of the bad `S1` gets no E0700 |
| `check/1291-bootstrap-limit-too-large` | rejects | E0940 "`[bootstrap.limits] heap_mib` is too large" for `99999999999999999999` |

Accepting case for E0940 limits: `test/0015-limits-and-contracts` (unchanged).

## Review

- spec-reviewer (design): fix-then-ship — 6 MAJOR fixed in the note (scope of T-9c recorded, #455; non-primitive roots, #456; `no_member` named; dedup of E0210; literal-default and cycle cases added), 3 MINOR fixed
- spec-reviewer (review, 6d6c42bd): fix-then-ship — 3 MAJOR fixed in 31dcd8ab (E0210 dedup keyed on variables; decisions rows landed; impl_for chain deferred, #461), 3 MINOR fixed; out-of-diff bugs to #462
- rust-reviewer (review, 6d6c42bd): fix-then-ship — 4 MAJOR fixed in 31dcd8ab (mismatched-call E0210 cascade; dedup scan; case coverage), 1 MINOR fixed (depth-cap comment), 2 MINOR left (forall_codec guard unreachable; chain-walk allocation)
- spec-reviewer (round 2, 1f513c9a): ship
- rust-reviewer (round 2, 1f513c9a): fix-then-ship — 1 MAJOR (float `len` bounds also gave an empty-range E0201) and 1 test gap fixed in the final commit
