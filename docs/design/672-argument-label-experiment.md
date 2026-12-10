# 672: argument-label experiment switch

**Implements:** DOC-EVAL "Experiment 1: how arguments are labeled" (rev 16), against DOC-SPEC 5
(parameters, rev 815 lines 445-449), DOC-SPEC 4 (constructors, line 410), DOC-SPEC 14 (diagnostic
names, lines 2050-2058). **Pitfalls:** W-6. **Status:** removed after the run (decision XP-12)

This is a measurement (#672). Nothing here changes DOC-SPEC. The `agl` binary that ships behaves
byte for byte as it does today: checks, fixes, `agl explain`, the diagnostic registry and the docs.


**Removed.** The run kept rule A (#672, results in aglet-bench as runs `20261209-170947-labels`
and `20261209-213009-labels-sonnet`), and the user chose not to run the experiment again. The switch, its
diagnostics, its cases and the harness's variants were removed (XP-12); tasks 25–32 and the
harness's guard on given files stay. The rest of this note describes the removed build.

## Rulings (both accepted as proposed, 2026-12-09)

**R-1. The switch strains INV-8 and INV-11.** Under B and C the `;` has no meaning, so `;` and `,`
are two ways to write one parameter list (INV-8), and a manifest key that no help text names turns
off `call-positional-type-duplicate` and `call-bool-label-missing` (INV-11: no way to silence a
diagnostic, every bypass queryable). The issue requires both the inert `;` and the hidden key.
Proposed: the whole experiment sits behind a cargo feature, `experiment`, off by default. The
default binary does not know the key (`package-manifest-invalid`), registers none of the new names
and keeps both invariants. Only the harness's build has the feature, and there the two invariants
are knowingly relaxed for the length of the experiment. The alternative that keeps INV-8 inside
the experiment too (reject `;` under B and C) loses the exact A to B to A round trip the issue
asks for.

**R-2. The C column of the variant table contradicts the C rule.** The table (issue and DOC-EVAL)
writes `s.slice(from: 2, to: 5)` under C. The rule, "at most one unlabeled argument, the first",
with "`;` carries no meaning", gives `s.slice(2, to: 5)`: the receiver is not an argument, so
`from` is first. The table's form follows only if the declaration decides whether the first
argument is labeled, which gives the `;` a meaning again. Proposed: the rule text wins, C writes
`s.slice(2, to: 5)`, and a `Bool` first argument is the only labeled first argument.

## Scope

Sequential PRs: (1) the switch and its diagnostics, (2) `agl fix` conversion, (3) harness changes
and per-variant guide, (4) eight tasks, (5) the run and its triage. The reader half of DOC-EVAL
waits for the reader panel.

## Design

**The setting**, compiled in only with `--features experiment` (`agl-check`, `agl-syntax`, `agl`):

```toml
[bootstrap.experiment]
labels = "today"   # A   | "always" (B) | "first" (C)
```

`Manifest.labels: Option<LabelRule>`. `None` is today's behaviour. `Some(Today)` is A as measured:
today's rule plus the finer diagnostics below. The root package's rule governs every unit in
the run, std and dependencies included, bodies and signatures alike (XP-8): a dependency must be
written in the root's form. Documented here only.

**Where the rule is applied.** `LabelRule::labeled(index, &ty) -> bool` is the one function that
decides. It is called at every place a declared signature's `Param` is built, and the note's claim
is checked by a test that greps for `labeled:` literals outside this list:

| Site | Under B and C |
| --- | --- |
| `env.rs:1319-1349` (source signatures), `std_sigs.rs:1033-1064` (std) | rule applied |
| `env.rs:3030` `prelude_iface_sig` (`Ord.cmp` and the like), `env.rs:3111` `test_sig` (`t.equal`), `infer.rs:4086` and `member.rs:1563` (`.of`), `convert.rs:63` (conversions) | rule applied, using the names these signatures already give their parameters |
| `inline.rs:79/446` (its own `Param`, read from the AST for `@deprecated` inlining) | rule applied, so the migration fix still binds arguments |
| `member.rs:1994/2563` (`I.m(x, y)`, receiver passed as first argument) | the receiver stays unlabeled and is not counted: `y` is the first argument, so C keeps `I.m(x, y)` and B writes `I.m(x, other: y)` |
| `infer.rs:4170-4190` (call through a function value), `infer.rs:3740-3765` (constructors) | untouched: positional, and DOC-SPEC 4, in all three variants |
| `kinds.rs:243` (`main`'s parameters, read from the source) | untouched: `main` is never called |

Under B and C `sig::check` does not run and the `;` parses, is kept by `agl fmt`, and is ignored.

**The three forms the issue names.**

| Form | A | B | C |
| --- | --- | --- | --- |
| Function and method calls, std and `Test` included | by `;` | all labeled: `xs.push(item: x)` | first unlabeled: `xs.push(x)`, `s.slice(2, to: 5)` (R-2) |
| Constructors, and their patterns | DOC-SPEC 4, unchanged | same | same |
| Call through a function value | positional | positional | positional |
| A closure passed as an argument | follows the rule of the parameter it fills; its own parameters carry no labels | same | same |
| `impl` members | side of `;` and labeled names match the interface (IM-4) | every name matches | every name but the first (the first too when `Bool`) |

**Diagnostics**, with the setting present. One per offending argument, each with its own fix, so
no fix mixes applicabilities. A call with the wrong number of arguments is one
`call-arguments-mismatch` and nothing else, as today.

| Name | Cause | Fix | A | B | C |
| --- | --- | --- | --- | --- | --- |
| `call-label-missing` (new) | an argument needs its label | safe: insert `name: ` | yes | yes | yes |
| `call-label-forbidden` (new) | a label where the rule allows none | safe: delete it | yes | no (cannot occur) | yes |
| `call-label-unknown` (new) | a label that names no parameter of the callee | safe: rename | yes | yes | yes |
| `call-label-mismatch` (new) | a label that names another parameter (a reordering) or is written twice. The call's only label diagnostic, at the first such label (XP-4) | none | yes | yes | yes |
| `call-arguments-mismatch` | wrong number of arguments | none | yes | yes | yes |
| `call-bool-label-missing`, `call-positional-type-duplicate` | declaration checks | none | yes | no | no |

That table is the label-related set the harness counts, per variant. Each new name has one
`agl explain` text, the same in all three variants. A fix is offered only when the label, its
colon and the expression are adjacent tokens; a comment between them leaves the diagnostic with no
fix.

**`agl fix` as the converter.** Change `labels`, run `agl fix`, then `agl fmt`. Declarations are
not touched, so the `;` survives and A to B to A restores the file. A source is convertible when
`agl check` is clean under its own rule and, when the target is A, its declarations pass A's two
declaration checks (XP-11). A round-trip test (A-B-A, A-C-A, B-C-B) runs over every
reference solution and hidden test in `g1/tasks` and over the `fix` cases.

As built (second PR): the converter needed no compiler change. The fix cases are a kind of their
own, `conformance/experiment-fix/`, in the `fix/` layout, because `agl fix` in the default build
rejects their manifests; `fix_suite.rs` runs it, and the round trip, only in the feature build.
`format-file-not-canonical` carries a safe fix, so `agl fix` alone already leaves the file
formatted; the round trip still runs `agl fmt`, as the procedure says. Converting to A also needs
declarations that pass A's two declaration checks, which B and C do not run: a file first written
in B or C with `fn f(x: Int, y: Int)` converts its calls and is left with
`call-positional-type-duplicate` (XP-11, `experiment-fix/1002-labels-b-to-a-declaration-checks`).
Every file derived from an A source passes them.

**Harness (`g1/harness`), all behind `--labels a|b|c`.**

- Derived files are generated by `g1/variants.py` into `g1/variants/<b|c>/<task>/agl/` (reference,
  hidden test, `agl.toml` with the key). `g1/tasks` is not edited. `check.py` verifies them.
- `score()` (harness.py:310-319) stages the variant's `agl.toml` and hidden test. Today it would
  score every B and C run under the default rule with A-form tests.
- `safe_path` refuses writes to `agl.toml` (INV-12), in every variant, so a run cannot switch its
  own rule. This is a harness fix on its own; it gets its own issue.
- Guide: `g1/guide/guide-{a,b,c}.md` built from `agl guide`. Every `agl` fence converted by
  `agl fix`; for B and C `;` becomes `,` in fence declarations (one way, guide only) and the two
  A-only `reject=` fences (guide.md:689, :697) are dropped; the section on calls is replaced by
  hand-written `g1/guide/calls-{a,b,c}.md` of equal length and structure, posted on #672 first.
- Each prompt's `## AGL` block is rendered the same way at run time.
- A task that cannot be expressed in a variant is reported and left out of that variant's counts.

As built (third PR): `g1/variants.py`, `g1/build_guide.py`, `harness.py run --labels` and
`reference-tokens`, checked by `g1/check.py` and `g1/harness/test_labels.py`. All 24 tasks
convert to B and C. Departures from the list above, each recorded in the harness README:

- `agl guide` prints no A-only `reject=` fence (both are hidden in `guide.md`), so dropping them
  changes nothing today; the one printed `reject=` fence gets the label fixes alone, not `agl fix`,
  which would repair what it shows.
- Calls in the guide's running text (`t.equal(got, want: w)`, 18 forms) are converted by a table
  in `build_guide.py`, since `agl fix` reads no prose; the build fails on a prose call the table
  does not list. The guide's manifest fence shows the staged manifest, key included, in all three.
- The calls section of A is rewritten too, to the shape of B and C, and its example gains
  `scale(p, 3)` so that A, B and C each differ from the other two in it.
- No tokenizer for the run's model is reachable offline: `reference-tokens` falls back to a named
  lexeme count and records that. The run PR recounts with the API's token-count endpoint.
- A hidden-test failure whose only diagnostics are labels in the hidden test's own calls is
  detected in the scoring copy and reported on its own line (spec gap 3).
- The label counts cover every check of a run, the model's and the harness's, as the first run's
  diagnostic counts did; the per-call and distinct-call lines are beside them.

- The calls in a prompt's running text (`top_words("the cat", 2)`) are rendered too, in the AGL
  copy of the prompt only, by the label fixes the checker offers for each against the prompt's
  signatures: 61 of 113 change under B and 21 under C. Two stay in today's form under B because
  they are not AGL (`apply(("a", 0, 0), [credit 50, …])`, `eval(…, {x: 5})`).
  Under A the same rendering applies (since the eight wide-call tasks, #682): prompt prose is
  written without labels so that it reads the same for Go, and left as it was it showed calls
  rule A rejects (`to_minutes(9, 30)`) beside legal ones under B and C. 51 calls in 12 of the 32
  prompts change under A. A run without `--labels` gets the prompt as written.
- The two declaration names are counted as declarations, not as calls.

Further skews found here, for the triage:

- `agl explain` has one text per name in every variant (as designed above), and its examples are
  in today's form: under B, `agl explain foreign-test-form` shows `t.equal(add(1, 2), want: 3)`.
  The model's own tool can teach a form its rule rejects. Not converted: the texts are the
  compiler's. The triage reports how often `agl_explain` was called per variant.
- B's guide is longer than A's and C's by about 300 words, all of it labels.
- The model has no `agl query`, so under B it learns a std parameter's name from the guide's
  fences and from `call-label-missing`, which names it.
- A changed number of parameters in the solution fails the hidden test as
  `call-arguments-mismatch` and is reported under "other labels", not as a renamed parameter.
- `arg_type_mismatches` counts any argument of the wrong type, not only a swap, and a swap is two.

**Tasks and run.** Eight tasks `g1/tasks/25..32`, written in A. 32 tasks x 3 variants x 5 runs,
with model, effort and backend read from run 20261208-180542's `summary.json`; isolation probe
first; Go once. Reference tokens are counted with the run model's own tokenizer through the API's
token-count endpoint, named in the triage. Label diagnostics are reported per argument and per
call.

## Errors and recovery

A call with a label diagnostic is treated as `call-arguments-mismatch` is today: its arguments are
not typed against the parameters, so one swap gives one diagnostic. Must not appear: declaration
checks under B or C; a label diagnostic together with `call-arguments-mismatch` on one call;
anything new without the feature.

## Spec gaps

Each becomes a `docs/decisions.md` row (prefix `XP-`).

1. **A as measured is not A as shipped.** The issue wants a safe fix in all three variants and an
   unchanged default. So `labels = "today"` has the finer names and fixes and `main` does not.
2. **Constructors are outside the experiment.** B on them gives `Some(value: x)` and changes
   patterns. The issue's table defines the variants on functions and methods.
3. **Parameter names become API under B and C.** A model that renames a parameter fails the hidden
   test under B or C and not under A. The triage reports these failures on their own line.
4. Calls through function values being positional is code behaviour with no spec sentence.

**Known skews, to be carried into the triage.**

- `Test`'s hand-built signatures already have C's shape, so only B pays for the 454 `t.*` calls in
  `g1/tasks`.
- In A, two swapped positional arguments surface as a type error, which is not in the counted
  set. "Label diagnostics lower too" therefore leans toward A. The triage reports type mismatches
  at argument positions beside the label counts.
- The B and C guides are two fences shorter than A's outside the calls section.

## Conformance plan

The feature build's cases are a kind of their own, `conformance/experiment/`, run only with the
feature (and by `verify.sh` and CI, which gain a feature-build test step). The default build gets
one case under `check/`, skipped in the feature build. As written for the first PR:
`experiment/0001-labels-today`, `0002-labels-always`, `0003-labels-first`,
`1001-labels-setting-invalid`, `1002-labels-setting-unknown-key`, `1003-labels-today-errors`,
`1004-labels-always-errors`, `1005-labels-first-errors`, `1006-labels-always-impl-names`,
`1007-labels-first-impl-names`, `1008-labels-comment-in-label`, `1009-labels-one-field-shorthand`,
and `check/1524-labels-key-default-build`. The `fix/` rows land with the second PR. The table
below is the plan those cases cover.

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/1NNN-labels-key-default-build` | rejects | no feature: `[bootstrap.experiment]` is `package-manifest-invalid` |
| `check/1NNN-labels-setting-invalid` | rejects | bad value, unknown key |
| `check/0NNN-labels-today` / `-always` / `-first` | accepts | per rule: function, method, std, `Test`, prelude interface (`impl Ord`), `.of`, conversion, `I.m(x, y)`, constructor, function value, closure argument, doc-example body, inert `;` |
| `check/1NNN-labels-<rule>-missing`, `-forbidden`, `-unknown`, `-mismatch` | rejects | each name under each rule where it can occur; `Bool` first under C |
| `check/1NNN-labels-<rule>-count` | rejects | wrong count: `call-arguments-mismatch` alone |
| `check/1NNN-labels-mixed` | rejects | one call, a missing and an unknown label: two diagnostics, no type error |
| `check/1NNN-labels-impl-names` | rejects | `impl` name mismatch under B and C |
| `check/1NNN-labels-one-field-shorthand` | rejects | PM-12 `Wrap(value: value)` unchanged under the setting |
| `check/1NNN-labels-comment-in-label` | rejects | diagnostic with no fix |
| `experiment-fix/0001-labels-a-to-b`, `0002-labels-a-to-c`, `0003-labels-b-to-a`, `0004-labels-c-to-a`, `0005-labels-rename` | accepts | conversion (nested and multi-line calls, `mut` and `take` arguments, chains, std, doc example, `spec/`), safe rename |
| `experiment-fix/0006-labels-deprecated-inline` | accepts | `@deprecated` inlining still binds, and stays safe, under B |
| `experiment-fix/1001-labels-comment-kept` | rejects | a comment inside a label: the rest converts, the label is reported, exit 1 |
| `experiment-fix/1002-labels-b-to-a-declaration-checks` | rejects | converting to A a file whose declarations fail A's checks: calls convert, the declaration is reported (XP-11) |

## Seen, not filed

- A label diagnostic can stand beside `call-type-argument-missing` on one call, as
  `call-arguments-mismatch` does today: `opt(None, xs: [])` under `always`.
- `package-dependency-invalid` says "run `agl check` in it", which uses the dependency's own rule.
- Base accepts a receiver after `;`: `fn m(; self, by: Int)`.
- Under `first`, a `@deprecated` impl member whose `Bool` stands where the interface has `Self`
  loses its inline fix; it never gets a wrong one.

- Under `always`, `Point.shift(p, 1)` gets `call-method-receiver-missing` with no fix; `today`
  offers a safe one.
- `harness.py` `safe_path` lets a run overwrite `agl.toml`; filed separately (see Harness).

## Review

Built in the first PR: the switch, the rule, the four names and their fixes. Decisions XP-1 to
XP-10. `Bool` is judged as written and impl members take their labeling from the interface (XP-7).

- spec-reviewer (design, uncommitted draft): fix-then-ship — 1 BLOCKER put to the user as R-1,
  8 MAJOR (one put to the user as R-2, seven fixed in this revision), 2 MINOR fixed.
- spec-reviewer (review, 9096d8dd): fix-then-ship — 5 MAJOR fixed in d6435e54, 2 MINOR fixed
- rust-reviewer (review, 9096d8dd): fix-then-ship — 2 MAJOR fixed in d6435e54, 3 MINOR fixed
- spec-reviewer (review round two, d6435e54): ship once the XP- rows land (they do, in this commit) — no new BLOCKER or MAJOR
- rust-reviewer (review round two, d6435e54): ship

Built in the second PR: `conformance/experiment-fix/`, its runner and the round trip. Decision XP-11.

- spec-reviewer (review, 8947639d): fix-then-ship — 1 MAJOR fixed (XP-11 and its case)
- rust-reviewer (review, 8947639d): ship — 3 MINOR fixed

Built in the third PR: the harness side (`g1/variants.py`, `g1/build_guide.py`, `harness.py run --labels`).

- spec-reviewer (review, e23a63e9): fix-then-ship — 3 MAJOR (prompt prose now rendered per variant; the renamed-parameter check ignores layout; the `agl explain` skew recorded above), 3 MINOR fixed
