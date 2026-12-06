# 051: tests are named test_

**Implements:** DOC-SPEC 12 (the test bullet), 14 (E0802, E0803, the E0043 idiom row), 16 (item 21);
handoff notes D-44 (revises D-35). **Issue:** #227. **Status:** built

## Scope
- The runner runs a function only when its name starts with `test_` and it has a test's shape
  (TS-6's predicate, unchanged otherwise).
- E0802: a `test_` function in a test file that is not test-shaped, and every use of one.
- E0803: a helper (any other top-level `fn`) in a test file that nothing uses, with a fix that adds
  the prefix when the helper is test-shaped.
- E0043's advice (`TEST_ADVICE`) and its explain text say `fn test_name(t: Test)`.
- Every test in `conformance/`, `crates/*/tests` and the docs site renamed (done mechanically in the
  first commit, before any checker change; counts in `expected.txt` unchanged).
- Not in scope: `///` doc examples (no named function), benches, the `--integration` runner.

## Design
- New module `agl-check/src/test_fns.rs`, which owns the predicate and the post-pass:
  - `shape(ast, f) -> Result<(), Misfit>`: TS-6's checks, moved from `lower`, with the reason for a
    miss (`Public`, `Generic`, `Params`, `Result`). A written `-> ()` counts as no result (TN-10).
  - `is_test(ast, f)`: the `test_` prefix and `shape`. `lower::tests` uses it.
  - `check(pkg, tables, units, resolved, out)` runs after the scope walk, beside `imports::finish`.
- The scope walk records each use of a module-level `fn` item in `Resolved::fn_uses`:
  `FnUse { unit, node, span, from, reported, discard }`.
  - `from` is the outermost open `FnDecl`.
  - `reported` means E0197, E0801 or E0821 already covers the use.
  - `discard` marks the whole value of `let _ = f`.
  - `Resolved::unresolved` is set when the file has an unknown lower-case name.
- Helpers form a call graph. A helper counts as called when some member of its call cycle has a use
  from outside every helper, or a call from a helper outside that cycle (TN-5). Reachability is
  computed once per helper, at O(n·(n+e)) over the module's helpers.

## Errors and recovery
- **E0802 at a declaration.** Reported at the name of each top-level `test_` fn in a test file whose
  shape misses, with the reason, and at an inherent method or interface member named `test_`
  (TN-2). No fix.
- **E0802 at a use.** Reported at each use of a well-formed test that no other code already
  reports. Uses of a malformed `test_` fn are not reported again (TN-9, ruling #229). A `test_` fn
  is never E0803.
- **E0803.** Reported at the name of each uncalled helper. The message names the prefix. The fix
  `rename to test_<name>` (`review`) is offered only when the helper is test-shaped, nothing names
  it, and no test file of the module spells the new name (TN-6).
- **Cascades.** There is no E0803 in a module where any test file has an unresolved lower-case
  name, and none for a helper that E0196 drops (TN-11).
- **Existing cases.** `check/1105` and `check/1110` gain E0803 for helpers that are really uncalled
  (`real`, `via_bound`, `borrows_through_a_type`, `quoted`). Their other codes are unchanged. A use
  through an import that E0801 rejects still counts as a call (`seed`).

## Spec gaps
TN-1 to TN-11 in `docs/decisions.md` ("Test names"). TS-6 is revised. TN-9 is a `ruling` (#229).
The integration runner is #230.

## Conformance plan
| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0110-test-prefix` | accepts | tests (any parameter name, `Result`), called helpers (Test-taking or not, as a value), a mutually recursive pair entered from a test, `test_` in a shipped file, an uncalled method, an integration test |
| `check/1250-test-prefix-signature` | rejects E0802 | pub, generic, two params, none, labeled, wrong type, wrong result, methods (inherent and interface), a misnamed helper's call (not reported), shipped `test_` (E0800 alone), `-> ()` (E0010 alone) |
| `check/1251-test-called` | rejects E0802 | a call, a value use, a recursive call, a use from another test file |
| `check/1252-helper-never-called` | rejects E0803 | fix offered and withheld (not test-shaped, self-named, name taken, discarded), self-recursive, a cycle, a chain (one report), E0196 alone |
| `check/1253-helper-call-typo` | rejects E0199 | the typo guard |
| `check/1254-test-prefix-in-spec` | rejects E0802, E0803 | spec and integration files; E0821 alone for a use of an integration test |
| `test/0002-test-discovery` | runs | a called test-shaped helper is not run |
| `parse/1008`, `check/1107` | reblessed | E0043's advice names `fn test_name(t: Test)` |

## Review
- spec-reviewer (design, 10ab43e): fix-then-ship. 1 BLOCKER and 7 MAJOR were fixed in the design
  above (discards, reported uses, `-> ()`, fix safety, methods, the ruling #229, E0196, coverage).
  MINORs: cycles fixed (TN-5), the integration runner deferred (#230), the plan completed.
- rust-reviewer (review, ec3da98): fix-then-ship. The 1 MAJOR is fixed in 5b84d2e: the fix now
  checks the module's item table. MINORs:
  - Tarjan components replace the O(n²) reachability.
  - The fix check is lazy.
  - The `reported` comment was added.
  - The module-wide typo guard is pinned (`check/1253`).
  - `mut` and `take` parse only on `self`, so that `Misfit` arm is only defensive.
- spec-reviewer (review, ec3da98): fix-then-ship. All 5 MAJOR were fixed in the fix pass:
  - TN-8 and TN-2 were narrowed and pinned.
  - `seed`'s cascade was removed.
  - The shipped-name collision was fixed in 5b84d2e.
  - `-> ()` and the E0801/E0197 suppression are pinned.

  MINORs:
  - `Result<Int, _>` is pinned.
  - Doc examples are recorded as TN-12 (#37).
  - Not taken: narrowing the typo guard; E0803 appearing only after an E0010 or E0161 fix, since the
    safe fix applies first.
- PR review (#235, after the rebase onto the LB-1 merge): five findings, all fixed.
  - The rename fix now also checks the module's shipped files for the new name.
  - E0803 names the prefix only for a helper shaped like a test.
  - A foreign idiom no longer holds back E0803 (`check/1255-helper-beside-idiom`).
  - `member` no longer clones the import's path.
  - E0197 on another module's test no longer advises `pub`.

