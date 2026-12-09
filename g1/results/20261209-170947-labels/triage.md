# Triage, argument-label experiment (#672), run 20261209-170947

Experiment 1 of the evaluation plan: does a call rule with no author choice in it do better than
today's for a model writing AGL?

**Setup.** Backend `claude-code` (`claude -p`, CLI 2.1.323), model `claude-opus-5-5`, effort
`high`, as in run 20261208-180542. Repository at `6f2f48e9` (clean), the experiment build of
`agl`. 32 tasks, three variants, 5 runs each (seeds 0 to 4): 480 AGL runs, and Go once on the 32
tasks as the control. `--jobs 4`, so timings are not comparable with the first run; tokens and
tool calls are. The isolation probe passed before the run. The four `harness.py run` calls ran
one after another (a, b, c, Go), each into its own directory outside the checkout, and their
records are gathered here.

## Measures

| Measure | A (`today`) | B (`always`) | C (`first`) |
| --- | --- | --- | --- |
| Tasks passed | 32/32 | 32/32 | 32/32 |
| Runs passed | 160/160 | 160/160 | 160/160 |
| Output tokens, median per run | 2254 | 2254 | 2223.5 |
| Output tokens, median per run, spread over the five run indexes | 2203 to 2330.5 | 2223 to 2312 | 2133.5 to 2310 |
| Tool calls, median per run | 7 | 7 | 7 |
| Rounds, median per run | 1 | 1 | 1 |
| Output tokens, total | 415917 | 391699 (-5.8%) | 395217 (-5.0%) |
| Output tokens, total, spread over the run indexes | 80397 to 86874 | 76488 to 80915 | 77182 to 81713 |
| Tool calls, total | 1205 | 1109 (-8.0%) | 1159 (-3.8%) |
| Label diagnostics | 58 | 10 | 18 |
| Distinct calls with a label diagnostic | 30 | 10 | 18 |
| Declarations with a label diagnostic | 24 | 0 | 0 |

Label diagnostics by name (diagnostics, which here equals calls or declarations):

| Name | A | B | C |
| --- | --- | --- | --- |
| `call-arguments-mismatch` | 33 | 9 | 18 |
| `call-positional-type-duplicate` | 24 | 0 | 0 |
| `call-label-forbidden` | 1 | 0 | 0 |
| `call-label-missing` | 0 | 1 | 0 |
| `call-label-unknown`, `call-label-mismatch`, `call-bool-label-missing` | 0 | 0 | 0 |

No run failed on a label in the hidden test, no argument had the wrong type, and `agl explain`
was never called. Go passed 32/32. `summary.md` has the per-task table and the per-run lines.

Reference solutions, once per variant, counted with `g1-lexemes-1` (the harness's lexeme count,
not a model tokenizer): A 12168, B 13060 (+7.3%), C 12277 (+0.9%); hidden tests 26190, 30340,
26939.

## The decision rule applied

> B or C replaces A only if it lowers median output tokens or median tool calls by at least 10%
> against A, with label diagnostics lower too and no task lost. A tie, or a difference inside
> the spread between runs, keeps A.

- **B.** Median output tokens 2254 against 2254: 0%. Median tool calls 7 against 7: 0%. Label
  diagnostics are lower (10 against 58) and no task is lost, but neither median moves. B does
  not pass.
- **C.** Median output tokens 2223.5 against 2254: -1.4%, inside A's own spread between runs
  (2203 to 2330.5). Median tool calls 7 against 7: 0%. Label diagnostics are lower (18 against
  58) and no task is lost. C does not pass.

**Outcome: keep A, today's rule.** Neither variant reaches the 10% line on either median.

## What could have skewed the result

- **The tasks still saturated.** Every one of the 480 runs was green at the end of round 1.
  Pass rate and rounds tell nothing apart, and the median run makes 7 tool calls under every
  rule.
- **The eight wide-call tasks drew almost no label diagnostics.** Tasks 25 to 32 account for 4
  of the 86 label diagnostics, all `call-positional-type-duplicate` in 31-masking under A (the
  model's own helper declarations). On those tasks alone the median output tokens are 2339.5
  (A), 2500 (B) and 2435.5 (C): B and C are higher, as their calls are longer. The totals there
  are lower for B and C (107441, 100127, 101599), so a few long A runs carry A's total.
- **Most label diagnostics are about constructors, not calls to functions.** All 27 of A's
  `call-arguments-mismatch` in 10-expression-eval, and C's 12, are a variant built without its
  labels (`Plus(a, b)`). The 6 to 8 in 11-inventory under each rule are `Inventory(…)`, the same
  mistake under A, B and C. The constructor rule is the same in all three variants, so these
  say little about the call rule; B's lower count in task 10 is the one place where labelling
  everything seems to have carried over to constructors.
- **A's remaining diagnostics are the author's choice the experiment asks about.** 24
  `call-positional-type-duplicate`, in seven tasks, each a helper the model declared with two
  positional parameters of one type. B and C cannot produce that diagnostic. This is the
  clearest effect of the rule in the run, and it costs A about one extra check per occurrence,
  which shows in the totals (-5.8% and -5.0% tokens, -8.0% and -3.8% tool calls) and not in the
  medians.
- **Prompt prose.** Since #683 the calls quoted in a prompt are legal under each rule, A
  included. Method calls quoted without a receiver (28-canvas) stay unlabelled under all three.
- **The guide.** B's guide is longer than A's and C's by about 300 words, all of it labels.
  `agl explain` shows today's form under every rule, and was not called.
- **27-shipping-quote** has a `Bool` first, so every call is fully labelled under all three
  rules; it compares the declaration forms only.
- **Order of the runs.** The variants ran one after another, not interleaved, about a
  quarter of an hour apart. A change in the backend during the run would land on one variant.
- **Diagnostics are counted per check**, so a call left wrong over several checks counts each
  time; the distinct-call line counts it once.

## What could not be done

- Reference tokens with the model's own tokenizer: no tokenizer for `claude-opus-5-5` could be
  reached (`No module named 'anthropic'`), so the count is in lexemes.
- A run at `--jobs 1`: timings here are noisier than the first run's and are not reported.

## A separate reading

The rule above is the one fixed before the run, and it keeps A. Apart from it: the totals and the
diagnostic counts both lean towards B and C, by less than the 10% the rule asks for, and the
difference comes from a small number of A runs that pay for a rejected helper declaration or a
rejected constructor. Medians do not see those runs. A task set that does not saturate, or a
measure of the tail (the 90th percentile of tokens per run), would be needed to say more.
