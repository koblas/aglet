# G1-5 triage, run 20261208-180542

The first G1 gate run (#590) on the terms ruled on #585.

**Setup.** Backend `claude-code` (`claude -p`, CLI 2.1.323), model `claude-opus-5-5`, effort
`high`. 24 tasks, AGL and Go, 3 runs per task (seeds 0, 1 and 2), up to 8 rounds each. A task
passes when 2 of its 3 runs pass. The isolation probe passed before the run.

## Verdict

| Language | Tasks passed | Rate | Re-check median / max | Test median / max |
| --- | --- | --- | --- | --- |
| AGL | 24/24 | 100% | 0.009 / 0.021 s (line 1 s, 0 over) | 0.009 / 0.312 s (line 10 s, 0 over) |
| Go | 24/24 | 100% | 0.085 / 0.525 s (`go vet`) | 0.266 / 3.075 s (`go test`) |

AGL / Go = **100%**, so the verdict is **pass** (pass at 80% or more, stop below 50%). The timings
were measured but do not gate.

**The task set saturated.** All 144 runs in both languages were green, and the hidden tests
passed, at the end of round 1. Success rate therefore cannot tell the two languages apart. The
difference shows in effort instead:

| Per run | AGL | Go |
| --- | --- | --- |
| Tool calls (`tool_use` blocks), median / max | 7 / 13 | 5 / 7 |
| Output tokens, median | 2,328 | 1,694 |
| Notional cost, all 72 runs | $7.54 | $4.42 |

The coordinator counted tool calls differently and got 6 / 9 against 4 / 5. Both counts show the
same gap.

## AGL diagnostics by cause

No AGL run failed. Every diagnostic below was cleared inside round 1. The causes use the
categories #590 names, and the issue bar is the one #591 set.

| # | Cause | Category | Codes (count) | Tasks (runs) | Filed |
| --- | --- | --- | --- | --- | --- |
| 1 | An index cursor is written as `var i = 0` (or `-1` as a sentinel) and used where `Natural` is needed. The checker keeps no facts about a `var` (DOC-SPEC interval rules), so even `if start >= 0 { s.slice(from: start, …) }` is rejected. The model then takes the `Natural.of` fix or retypes the cursor | language rule the model fights, plus a guide gap: the guide never says a `var` is not narrowed | `contract-refinement-not-proved` (43) | 01, 02, 12, 15, 18 (11 of 15 runs; 15 took 7 to 9 per run) | #612 (`post-g1`) |
| 2 | Two positional parameters of one type, in functions and in variant fields. 10's variants `Plus(left: Expr, right: Expr)` became labelled, so its positional calls cascaded | language rule the model fights: **W-6** | `call-positional-type-duplicate` (12), `call-arguments-mismatch` (14, in 10) | 03, 04, 06, 09, 10, 16 | measurement only (W-6) |
| 3 | `is_none` and `is_err` are called, but std has only `is_some` and `is_ok` (DOC-SPEC std, prelude). The diagnostic offers no fix | missing library, and a diagnostic that did not lead straight to the fix | `name-member-unknown` (9) | 01, 05, 12, 19, 22 | #613 (`post-g1`) |
| 4 | Files written by hand and then checked before `agl fmt` ran. One `agl fmt` call always cleared them | friction; the diagnostic worked | `format-file-not-canonical` (60) | 20 tasks | none |
| 5 | A local named the same as a module function (`iv`, `item`) | language rule (no shadowing); the message was clear | `name-shadowing-forbidden` (9) | 06, 11 | none (below the bar) |
| 6 | `break` or `continue` through a `match` or `select` needs a label. The model used `agl fix` | the diagnostic worked (safe fix) | `syntax-loop-label-missing` (4) | 14, 23 | none |
| 7 | `{list}` in an f-string. The hint gave `string.debug(...)` | the diagnostic worked | `type-bound-not-satisfied` (2) | 01, 08 | none |
| 8 | `Map.from([])` with no type arguments, and positional record construction | diagnostic worked | `call-type-argument-missing` (3), `call-arguments-mismatch` (3) | 11 only | none |
| 9 | Single-task leftovers | | `call-value-unused`, `type-value-mismatch`, `import-name-unused`, `name-binding-unused` | 11, 19, 23, 16 | none |

**Nothing reached the #591 bar.** There was no unsound accept, no false reject (each rejection
follows a rule in DOC-SPEC), and no tooling blocker. Causes 1 and 3 hit five tasks each and carry
a concrete, cheap remedy, so each is filed as `deferred` + `post-g1`, as #591 says for an issue
filed below the bar.

**Expected watch items.** W-6 hit 6 tasks (cause 2). W-3, W-4 and W-14 had no hits: no
diagnostic came from capabilities, effectful iteration or `List` against `Seq`.

**Parked issues.** No task hit an issue labelled `post-g1`, so none was relabelled.
