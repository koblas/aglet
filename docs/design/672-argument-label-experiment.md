# 672: argument-label experiment switch

**Implements:** DOC-EVAL "Experiment 1: how arguments are labeled" (rev 16), against DOC-SPEC 5
(parameters, rev 815 lines 445-449), DOC-SPEC 4 (constructors, line 410), DOC-SPEC 14 (diagnostic
names, lines 2050-2058). **Pitfalls:** W-6. **Status:** reviewed; R-1 and R-2 accepted by the user on 2026-12-09

This is a measurement (#672). Nothing here changes DOC-SPEC. The `agl` binary that ships behaves
byte for byte as it does today: checks, fixes, `agl explain`, the diagnostic registry and the docs.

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
`agl check` is clean under its own rule. A round-trip test (A-B-A, A-C-A, B-C-B) runs over every
reference solution and hidden test in `g1/tasks` and over the `fix` cases.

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
| `fix/0NNN-labels-a-to-b`, `-a-to-c`, `-b-to-a`, `-c-to-a`, `-rename` | accepts | conversion, round trip, safe rename |
| `fix/0NNN-labels-deprecated-inline` | accepts | `@deprecated` inlining still binds under B |

## Seen, not filed

- A label diagnostic can stand beside `call-type-argument-missing` on one call, as
  `call-arguments-mismatch` does today: `opt(None, xs: [])` under `always`.
- `package-dependency-invalid` says "run `agl check` in it", which uses the dependency's own rule.
- Base accepts a receiver after `;`: `fn m(; self, by: Int)`.
- Under `first`, a `@deprecated` impl member whose `Bool` stands where the interface has `Self`
  loses its inline fix; it never gets a wrong one.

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
