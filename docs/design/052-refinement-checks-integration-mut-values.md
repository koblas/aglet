# 052: Run-time refinement checks, integration tests, `mut` through function values

**Implements:** DOC-SPEC 4 (subtyping), 5 (`mut` parameters), 12 (refinements, tests), 14
(`agl test --integration`). **Issues:** #106 (IN-13), #230 (TN-D1), #130 (CL-3).
**Status:** built

## Scope

The batch handed over was #106, #130, #104, #208 and #230. That is too much for one reviewable
PR. This slice does #106, #230 and #130. Two issues stay open, each with a comment:

- **#104, return traces.** A trace changes how every `Err` value is represented. It must be
  started by `Err(…)`, `ok_or` and every native, extended by `?`, and continued through
  match-arm `Err` and `map_err`. It must also stay out of `==`, `Show` and the codecs, and that
  touches eval and every natives file.
- **#208, `--explore`.** It needs its own seed-derivation and replay decisions, and `--seed` is
  still tied to generators (step 6).

E0700 itself, the static proof, stays step 6, and a new `deferred` issue tracks it. Before this
slice only #106 tracked it.

## Design

### #106: a range check wherever E0700 would apply

DOC-SPEC 12 says an expression is accepted at a refined type when its interval lies inside the
range (E0700). The checker does not build E0700. It accepts every base-typed expression at a
refined type (`unify_top` relaxes refinements to their roots). This slice records exactly those
acceptances and checks them at run time.

- **Checker (`types/infer.rs`).** This is the success arm of the `Expect::Ty(e)` match, where an
  expression node `n` of type `ty` fits the expected type `e`. It pushes `(n, e, ty)` to a
  pending list. Recording happens nowhere else: `fits` and `unify_top` also run speculatively,
  under `attempt`, from operators and `member_fit`. The list is settled after the file, as
  `lits` is. An entry is kept only when all of these hold:
  - the settled `e` is a refinement;
  - the settled `ty` is not `Never` or `Unknown`;
  - `e` is not on the refinement chain of `ty`, so a `Pct` given where `Pct` is expected
    checks nothing.

  Kept entries go to the new `Facts::refine_in: HashMap<u32, Vec<RefineOf>>`. The vector is the
  chain from `e` down to its base: one entry for each level that is a refinement. `RefineOf`
  gains `Std(module, name)` for std refinements.
- **Lowering (`lower/body.rs`).** There is one hook, at the end of `Body::expr`. When `n` is in
  `refine_in`, the lowered expression is wrapped as
  `Expr::Refined { value, checks: Vec<(String, Refine)>, loc }`. Each check comes from the
  lookup `refine_of` already uses: `ids.refines`, `codec::prelude_refine`, or
  `std.refinement_check`. A level with no check is skipped (see RC-2).
- **Interpreter (`eval.rs`).** The value is evaluated, then `refine_holds` is applied for each
  check, outermost first. The first that fails stops the test with
  `Stop::Unsupported(refinement_unproved(name, check, value))`, at the expression's location. The
  `Natural`/`Positive` argument checks in `natives/` use the same helper, so a std site and a
  user site read the same.

**`mut` places (RC-5).** A callee typed with the base can write any value of the base back, so the expected-type check is not enough for these. The checker also records each name or field read whose type is a refinement (`Facts::place_refine`, from the linearity pass's `place_tys`). Lowering wraps a call that has a `mut` argument or a `mut self` receiver on such a place: the call runs, the place is checked, and the call's value is returned. This covers calls by name, calls through a value and std methods.

These are the sites, all through `Expect::Ty`: arguments to package functions, methods, lambdas
and std functions; a block's tail and `return`; a `let`/`var` annotation; assignment; record
and variant constructor fields; `Some`/`Ok` arguments and generic results, whose expected variable settles to the refinement; `if` and `match` arms; a lambda's tail; a constant's initializer. A block and its tail can both be recorded. The inner check fires
first, and the outer one costs one comparison.

### #230: `agl test --integration`

- `ir::TestFn` gains `integration: bool`. `lower::tests` also walks `FileKind::Integration`
  units, with the same `test_fns::is_test` predicate.
- `run_tests_with` takes `integration: bool`, and skips integration tests unless it is set.
  `main.rs` changes only inside the `Command::Test` arm. `--integration` no longer counts as
  "later".
- `t.system()` stays a not-built failure (step 5). A real `Io` does not exist in the
  interpreter. An integration test that uses only `t.io` and pure code runs.
- With `--integration`, `[filter]` applies to every test, as it does without the flag.
- `crates/agl/tests/test_suite.rs` reads an optional `args` file per case: one argument per
  line, appended to `agl test`.

### #130: a `mut` argument through a function value

`Expr::CallValue.args` becomes `Vec<Arg>`. Eval reads the `mut` places after every argument, as
`Expr::Call` does. It calls `call_value_out`, which is `call_mut` generalised to N arguments:
- a named function goes through `call_out`;
- a closure reads each parameter slot whose argument was `mut` back out of its frame.

It then writes the final values back. `mut_through_value` and `MUT_THROUGH_VALUE` go. A `mut`
lambda parameter that is a tuple pattern is an internal error: the parser gives `mut` only to a
name.

## Errors and recovery

No new diagnostics. A failed range check is a test failure of kind `not built`, at the
expression's span:

`` refinement not proved: `Pct` takes 0..=100, and the value is 150 (E0700 is not built yet, #NEW) ``

It is not a trap. `io.isolate`, a supervisor and `serve` do not catch it. It never reaches a `Trap` value, and it ends the whole test, or the whole run under `agl run` once that exists (RC-1). A refined constant out of range passes `agl check`, and fails each test that reads it (RC-4).

## Spec gaps

- **RC-1 (ruled (b) in #240, rev 465).** DOC-SPEC 9's trap list is complete and has no refinement kind. E0700
  rejects every unproved flow, so a conforming program never holds an out-of-range value. What
  should the bootstrap do in E0700's absence?
  - (a) a `Contract` trap, which `io.isolate` can observe, so it invents semantics;
  - (b) a not-built stop that fails the test;
  - (c) a new `TrapKind`.

  The suggested answer is (b), and this slice builds it. A `ruling` issue asks.
- **RC-2.** A `matching` refinement, a bound that is not a literal, and a refined refinement
  have no `ir::Refine`. Those levels go unchecked, and their `R.of` is already
  not built.
- **RC-3.** The checker relaxes refinements only at the top level. `Some(x)` and `Ok(x)` at
  `Option<Pct>`/`Result<Pct, E>` are checked, because their argument's expected variable
  settles to `Pct`. A literal list or tuple at `List<Pct>`/`(Pct, Int)` is E0200, which the spec
  does not intend (#244).
- **RC-4.** A refined constant is checked where it is evaluated (above).
- **RC-5.** A `mut` place of a refined type is checked after write-back (above).
- **RC-6.** NaN is in no `Float` range, even an unbounded one, as `R.of` has it (#245).
- **RC-8.** A join of a refinement and its base takes its first operand's type (#253).
- **RC-9.** A std constructor's refined field records no site until #149.
- **RC-7 (ruled (a) in #246, rev 465).** Another module cannot make a `pub opaque` refinement's
  value from its base type, proved or not: E0197. That is deferred to #248.
- **TN-D1a.** `--integration` adds integration tests to the run. It does not run them alone:
  DOC-SPEC 12 says they run "only under" the flag, not that the flag excludes others.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `test/0041-refinement-checks` | accepts | In-range values pass at every site; `Pct` to `Pct` and `Pct` to `Int` add no check |
| `test/1023-refinement-unproved` | rejects | One out-of-range test per site: function, method, function-value, lambda and std argument; tail; `return`; `let`; literal; assignment; record and variant field; `Some`/`Ok`; generic result; `if`/`match` arm; lambda tail; returned closure; constant; `mut` write-back by name, through a value and by `mut self`; `len` and `Float` ranges; `Positive` |
| `test/0003-more-forms` | accepts | `refinement_ranges_are_not_checked_yet` moves to 1023 |
| `test/1005-std-failures` | rejects | `negative_natural` moves to the argument span, with the new text |
| `test/0042-mut-through-values` | accepts | `f(mut x)` through a local, a returned function, a lambda, `self(…)` and a constant |
| `test/1003-not-built-yet` | rejects | Its two #130 tests go |
| `check/1290-mut-through-function-value` | rejects | E0400, E0200 (missing `mut`, now with no empty name) and E0410 through a value |
| `test/1019`, `1020`, `1021`, `1022`, `1010` | rejects | Native range failures move to the argument's span, with the RC-1 text, where the checker types the argument. A std constructor's field is not typed (#149, RC-9), so the native's own check fires there |
| `test/0044-integration-filter` (`args`: `--integration helper`) | accepts | `[filter]` applies to integration tests too |
| `test/0032-group-lines` | accepts | `.or(-1)` at type `Natural` was a real E0700 violation: the length is converted to `Int` |
| `test/0043-integration-flag` (`args`: `--integration`) | accepts | Integration tests run, chosen by `test_`; the unit tests still run |
| `test/1024-integration-system` (`args`: `--integration`) | rejects | `t.system()` is not built |
| `test/0002-test-discovery` | accepts | Without the flag, integration tests still do not run (IN-4) |

## Review

- spec-reviewer (design, aa3db7a): fix-then-ship. Six MAJORs were fixed before the code:
  - RC-5 (write-back) was added;
  - RC-3 was corrected, and its E0200 was deferred (#244);
  - sites were added to the cases;
  - RC-4 (constants) was named;
  - the record step was made complete;
  - #130 got its rejecting check case.

  Of the MINORs: the run and task wording and the TN-D1a filter row were fixed, NaN was deferred (#245), and the opaque refinement went to a ruling (#246).
- spec-reviewer (review, 32fbcb2): fix-then-ship. Three MAJORs were recorded and pinned, not built:
  - std constructor fields are untyped (RC-9, #149);
  - the join takes its first operand (RC-8, #253);
  - RC-2, RC-6 and the `--integration` filter got their cases.

  Of the MINORs, the `Byte` range, the float text (`math.nan`) and the stale case comments were fixed.
- rust-reviewer (review, 32fbcb2): fix-then-ship. The MAJOR (RC-2 not pinned) was pinned in `0041` and `1023`. Of the MINORs:
  - `place_refine` now scans only `mut` arguments and receivers;
  - `walk` replaces the clones;
  - the doc comments were moved;
  - `Byte` got its range;
  - the `Bytes` length and an exclusive `Float` bound got cases;
  - levels already proved are not checked again.

  The pre-existing broken pipe went to #249.
