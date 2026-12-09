# G1 triage, run 20261209-092609

The second G1 gate run, on `main` at b413d76b. It measures the language after the two rounds of
post-G1 spec changes (D-49 to D-65) against the first run, 20261208-180542 (#614).

**Setup.** As run 1: backend `claude-code` (`claude -p`, keychain login), model `claude-opus-5-5`,
effort `high`. 24 tasks, AGL and Go, 3 runs per task (seeds 0, 1 and 2), up to 8 rounds each. The
guide is `agl guide` from the same build. The isolation probe and a `stub:reference` pass ran
first and passed.

## Verdict

| Language | Tasks passed | Rate | Re-check median / max | Test median / max |
| --- | --- | --- | --- | --- |
| AGL | 24/24 | 100% | 0.010 / 0.033 s (line 1 s, 0 over) | 0.009 / 0.214 s (line 10 s, 0 over) |
| Go | 24/24 | 100% | 0.087 / 0.552 s (`go vet`) | 0.275 / 3.833 s (`go test`) |

AGL / Go = **100%**, verdict **pass**. As in run 1, all 144 runs were green and passed the hidden
tests at the end of round 1, so the comparison is in effort and diagnostics.

## Against run 1

| Per run | Run 1 AGL | Run 2 AGL | Run 1 Go | Run 2 Go |
| --- | --- | --- | --- | --- |
| Tool calls, median / max | 7 / 13 | 7 / 19 | 5 / 7 | 4 / 6 |
| Output tokens, median | 2,328 | 2,211 | 1,694 | 1,749 |
| Notional cost, all 72 runs | $7.54 | $7.31 | $4.42 | $4.37 |

Tool calls are the harness's per-round count. AGL costs 1.67 times Go, against 1.71 in run 1.

| AGL diagnostics | Run 1 | Run 2 |
| --- | --- | --- |
| All | 165 | 154 |
| Without `format-file-not-canonical` | 105 | 78 |
| `contract-refinement-not-proved` | 43 | 3 |
| `name-member-unknown` | 9 | 1 |
| `name-shadowing-forbidden` | 9 | 0 |
| `call-positional-type-duplicate` | 12 | 11 |
| `call-arguments-mismatch` | 17 | 18 |
| `format-file-not-canonical` | 60 | 76 |

- **Refinements.** The run 1 leader nearly went: 43 to 3 (12, 15, 18). The guide now says a
  `var` gets no interval facts (#612), and the errors say what interval was known (#647).
- **Missing members.** `is_none`/`is_err` (#613) no longer appear; one `name-member-unknown` is
  left, in 08.
- **Shadowing.** None, although same-block rebinding is now also forbidden (#629).
- **W-6.** Two positional parameters of one type (`call-positional-type-duplicate`, 04, 06, 10,
  14) is unchanged.
- **Multi-field variants, written as tuples.** In 10, run 2, the model declared
  `Plus(left: Expr, right: Expr)` (and `Minus`, `Times`, `Divide`) but matched `Plus(l, r)` and
  built `Plus(Num(1), x)`. A constructor with two or more fields is labelled at every call, and a
  bare name in its pattern is a field name (DOC-SPEC 5, 4), so each arm is `match-field-unknown`
  (12: render, eval, collect, one per arm) and each test call `call-arguments-mismatch` (14). All 26 came
  from one `agl check`; the next write fixed every site and the run was green in round 1 with
  10 tool calls. Run 1's 10 (run 0) hit the same with 14 calls. The guide shows
  `Rect(width, height) =>` without saying the names must be the fields', which reads as
  positional. No diagnostic offered a fix, though both rewrites are mechanical.
- **Formatting.** `format-file-not-canonical` rose, 60 to 76 over 21 tasks: files are written by
  hand and checked before `agl fmt` runs, and one `agl fmt` call clears them. The five
  `format-return-redundant` (03, 07, 11, 21) are D-62's rewrite, now reported by `agl check` and
  applied by `agl fix`.
- **New, small.** `name-private-type-exposed` (14, 23), `name-value-unknown` (22),
  `call-return-missing` (18), `name-prelude-redefinition-forbidden` and `type-impl-misplaced`
  (08), one each or two. None reaches the bar for an issue.

**Privacy.** The records hold no API key, OAuth token, account e-mail or user config. The only
home-directory path is the `agl` binary's.
