# Triage, argument-label experiment (#672) with Sonnet, run 20261209-213009

The run of 20261209-170947 again, with `claude-sonnet-5-5` writing the code instead of
`claude-opus-5-5`. Nothing else differs.

**Setup.** Backend `claude-code` (`claude -p`, CLI 2.1.323), model `claude-sonnet-5-5`, effort
`high`. Repository at `6f2f48e9` (clean), the experiment build of `agl`. 32 tasks, three
variants, 5 runs each (seeds 0 to 4): 480 AGL runs, and Go once on the 32 tasks. `--jobs 4`. The
isolation probe passed with this model before the run. The variants ran one after another (a,
b, c, Go), about twelve minutes apart.

## Measures

| Measure | A (`today`) | B (`always`) | C (`first`) |
| --- | --- | --- | --- |
| Tasks passed | 32/32 | 32/32 | 32/32 |
| Runs passed | 160/160 | 160/160 | 160/160 |
| Output tokens, median per run | 2044.5 | 2115 (+3.4%) | 2021.5 (-1.1%) |
| Output tokens, median per run, spread over the five run indexes | 1930 to 2295.5 | 2047.5 to 2135 | 1979 to 2121.5 |
| Tool calls, median per run | 8 | 8 | 8 |
| Rounds, median per run | 1 | 1 | 1 |
| Runs that needed more than one round | 7 | 7 | 7 |
| Output tokens, total | 397915 | 366759 (-7.8%) | 369391 (-7.2%) |
| Output tokens, total, spread over the run indexes | 73248 to 85975 | 68766 to 77739 | 71370 to 78859 |
| Tool calls, total | 1347 | 1272 (-5.6%) | 1316 (-2.3%) |
| Label diagnostics | 179 | 74 | 332 |
| Distinct calls with a label diagnostic | 115 | 72 | 211 |
| Declarations with a label diagnostic | 20 | 0 | 0 |
| Type mismatches at an argument (not a label diagnostic) | 2 | 4 | 2 |

Label diagnostics by name (diagnostics / calls):

| Name | A | B | C |
| --- | --- | --- | --- |
| `call-label-missing` | 73 / 32 | 0 / 0 | 256 / 188 |
| `call-arguments-mismatch` | 79 / 79 | 74 / 74 | 76 / 76 |
| `call-positional-type-duplicate` | 23 / 20 | 0 / 0 | 0 / 0 |
| `call-label-forbidden` | 4 / 4 | 0 / 0 | 0 / 0 |
| `call-label-unknown`, `call-label-mismatch`, `call-bool-label-missing` | 0 | 0 | 0 |

No run failed on a label in the hidden test, and `agl explain` was never called. Go passed
32/32. `summary.md` has the per-task table and the per-run lines.

## The decision rule applied

> B or C replaces A only if it lowers median output tokens or median tool calls by at least 10%
> against A, with label diagnostics lower too and no task lost. A tie, or a difference inside
> the spread between runs, keeps A.

- **B.** Median output tokens 2115 against 2044.5: 3.4% higher. Median tool calls 8 against 8.
  Label diagnostics are lower (74 against 179) and no task is lost. B does not pass.
- **C.** Median output tokens 2021.5 against 2044.5: -1.1%, inside A's spread between runs.
  Median tool calls 8 against 8. Label diagnostics are higher (332 against 179), which fails
  the rule's second condition by itself. C does not pass.

**Outcome: keep A, today's rule**, the same outcome as with Opus.

## Against the Opus run

| | Opus A | Opus B | Opus C | Sonnet A | Sonnet B | Sonnet C |
| --- | --- | --- | --- | --- | --- | --- |
| Output tokens, median per run | 2254 | 2254 | 2223.5 | 2044.5 | 2115 | 2021.5 |
| Tool calls, median per run | 7 | 7 | 7 | 8 | 8 | 8 |
| Output tokens, total, against A | | -5.8% | -5.0% | | -7.8% | -7.2% |
| Tool calls, total, against A | | -8.0% | -3.8% | | -5.6% | -2.3% |
| Label diagnostics | 58 | 10 | 18 | 179 | 74 | 332 |
| Runs with more than one round | 0 | 0 | 0 | 7 | 7 | 7 |

- The medians agree: no rule moves either one by 10% for either model.
- The totals agree in direction and size: B and C write 5% to 8% fewer tokens in all than A.
- The diagnostics do not agree. With Opus both B and C had fewer than A. With Sonnet B has the
  fewest and C has the most, almost twice A's.

## What the diagnostics are

- **`call-label-missing` separates the rules for Sonnet.** B has none: with one rule and no
  exception, Sonnet never left a label out. Under C it left out 188 (256 counted over the
  checks), and under A 32 (73).
  - C, 06-merge-intervals, 107 diagnostics in all five runs: the model's own two-parameter
    helper called as `f(a, b)`. Under C the second argument needs its label even when the model
    wrote the helper itself; under A the model chooses and under B it labels everything.
  - C, 28-canvas (95, all five runs) and 30-seat-booking (34, two runs); A, 28-canvas (72,
    three runs): the method calls `set`, `hline`, `rect` written without labels. The prompt of
    28 quotes these calls without a receiver, so they are shown unlabelled under every rule
    (the skew noted for #682). B's prompt shows the same unlabelled calls and Sonnet made no
    mistake there.
- **`call-arguments-mismatch` is the same under all three (79, 74, 76)** and is constructors
  built without their labels (`Divide`, `Plus`, `Times` in 10-expression-eval, `Inventory` and
  `InsufficientStock` in 11-inventory). The constructor rule is shared, so this is a floor, not
  an effect of the call rule. With Opus, B was lower here; with Sonnet it is not.
- **`call-positional-type-duplicate` (23, A only)** is the model's own helpers declared with two
  positional parameters of one type, as with Opus (24).

## What could have skewed the result

- **Still saturated on pass rate**, though less on effort: 7 runs under each rule needed a second
  round, where Opus needed none.
- **The wide-call tasks did their work for this model.** Tasks 25 to 32 account for 92 of A's
  179 label diagnostics and 143 of C's 332, against 4 of 86 for Opus.
- **28-canvas's prose** shows unlabelled method calls under every rule. It costs A and C and not
  B, so part of C's and A's count there is the prompt, not the rule.
- **Diagnostics are counted per check and per argument**, so one call with three missing labels,
  left wrong over two checks, counts six times. The calls column counts it twice and the
  distinct line once.
- **Order of the runs**, the guide's length under B and the lexeme count of the reference
  solutions are as in the Opus triage.

## A separate reading

The fixed rule keeps A for both models. Beside it: B is the only rule under which neither model
produced a diagnostic about a call's labels in any number (Opus 1, Sonnet 0 `call-label-missing`),
and it costs nothing in the totals. C, which looked like B with shorter calls for Opus, is the
worst of the three for Sonnet on diagnostics: its one exception, the unlabelled first argument,
is where the weaker model slips. That is a point about B against C that the medians cannot show.
