# What has been measured

AGL makes one claim: code that a model writes is cheaper for a person to trust
in AGL than in Go. The claim is tested in gates. Each gate has a pass line and
a stop line, and both are written down before the run. This page gives every
result so far, the ones that went against AGL included, and the limits of each.

| Gate | Question | Result |
| --- | --- | --- |
| [G2, Speed](#speed) | Does compiled AGL run as fast as Go? | Pass: 0.99 times Go's time over fourteen programs |
| [G3, Loop](#loop) | Does a model finish a change in AGL as cheaply as in Go? | Pass: all 450 runs passed, at 1.05 and 1.07 times Go's cost |
| [G4, Review](#review) | Do AGL's tools stop more mistakes than Go's tools? | Not passed: 21 of 23 each. AGL has changed since, and the second run is not measured yet |

No result here comes from a person writing or reviewing AGL, and none from a
model that is not a Claude model. [What has not been measured](#not-measured)
lists the rest.

## Speed { #speed }

Fourteen programs, each written in AGL and in Go from the same description,
compiled and run in CI. A model wrote the AGL programs, and they had no tuning
round. Each number is AGL divided by Go, so under 1 favours AGL. The gate
passed on 28 December 2026, at commit `d95423cf`, with three runs on three
machines.

| Measure | Pass line | Three runs |
| --- | --- | --- |
| Run time, all programs | 1.25 or less | 0.990, 0.987, 0.995 |
| Run time, the worst program (`word-count`) | 2.0 or less | 1.706, 1.696, 1.555 |
| Peak memory | 1.5 or less | 0.866, 0.864, 0.892 |
| Check time for each line | 1.5 or less | 1.03, 1.00, 1.04 |

Limits:

- The runtime was made faster while these fourteen programs measured it. They
  are not held-out programs, and a fifteenth could do worse.
- No person and no model of another family checked the descriptions.
- One program takes 1.7 times as long as its Go version.
- Fourteen small programs say nothing about a large one.

The runs are public:
[52467853607](https://github.com/koblas/aglet/actions/runs/52467853607),
[52467900677](https://github.com/koblas/aglet/actions/runs/52467900677) and
[52469937156](https://github.com/koblas/aglet/actions/runs/52469937156). A
pull request that breaks a line now fails CI.

## Loop { #loop }

One program, a billing engine, was written in AGL, Go and Rust from the same
specification. A model was then given a change to make, with tests it could
not see, and worked until its own checks passed. Ten tasks were held out: no
session read them before the run. Each ran five times in each language with
Opus 5.6, Sonnet 5.6 and Haiku 5.5, on 30 and 31 December 2026, at commit
`e23be3c6`.

All 450 runs passed the hidden tests. AGL divided by Go, with the 90% range
from resampling the ten tasks:

| Measure | Pass line | Opus 5.6 | Sonnet 5.6 | Haiku 5.5, reported only |
| --- | --- | --- | --- | --- |
| Cost | 1.25 Opus, 1.5 Sonnet | 1.05 (0.95 to 1.17) | 1.07 (0.94 to 1.21) | 1.28 (1.08 to 1.64) |
| Total tokens | 1.5 | 0.99 (0.83 to 1.21) | 1.35 (1.17 to 1.58) | 1.10 (1.01 to 1.22) |
| Wall time | 1.1 | 0.99 (0.88 to 1.15) | 1.01 (0.92 to 1.13) | 1.07 (1.00 to 1.16) |
| Lines changed outside tests, median | 1.0 | 0.91 (0.62 to 1.36) | 0.98 (0.76 to 1.33) | 0.95 (0.67 to 1.48) |
| Lines of tests changed, median | none | 1.21 | 1.81 | 1.00 |

The three languages side by side, as means, with the median for lines:

| Measure | Opus 5.6: AGL, Go, Rust | Sonnet 5.6: AGL, Go, Rust |
| --- | --- | --- |
| Cost, USD | 0.75, 0.71, 0.65 | 0.43, 0.40, 0.37 |
| Total tokens, thousands | 267, 270, 203 | 422, 312, 266 |
| Wall time, seconds | 78, 78, 70 | 80, 79, 71 |
| Lines changed outside tests | 44.5, 49, 67.5 | 47.5, 48.5, 67.5 |

What this shows: a model that was not trained on AGL makes a change in it for
about what the change costs in Go. It does not show that AGL is cheaper.

Limits:

- Rust passed as many runs and was cheaper and faster than both AGL and Go.
  Its changes were longer.
- Every run passed in every language, so these tasks show no difference in
  success.
- With ten tasks the ranges for time and for lines reach past their pass
  lines, and so does Sonnet's range for tokens. Another ten tasks could land
  on the other side.
- The rule that lines changed leaves tests out was made after a trial run had
  been seen. With tests counted, a change in AGL is longer than in Go.
- Only Claude models ran.
- AGL gained interface-typed values, access types and new error rules after
  this run. No figure here covers them; the re-check is not measured yet.

The harness, the thirty open tasks and the full tables are in
[`g3/`](https://github.com/koblas/aglet/tree/main/g3). The held-out tasks and
the raw records are not public, because a task that is public cannot be held
out again.

## Review { #review }

A mistake of a kind that models make is planted in the billing engine, in AGL
and in Go. The count is how many each language's tools stop before a person
sees the change: the compiler, the linters, the tests and, for Go, the race
detector. Go was held to a strict profile: its usual linters and eight tools
written for this gate. There were 69 mistakes, and 23 of them were held out
for the one deciding run, on 1 January 2027.

| Mistakes stopped | AGL | Go |
| --- | --- | --- |
| Held out, all tools | 21 of 23 | 21 of 23 |
| Open, all tools | 40 of 46 | 41 of 46 |
| Held out, without tests and the race detector | 10 of 23 | 5 of 23 |
| Open, without tests and the race detector | 17 of 46 | 10 of 46 |

The pass line was a gain of 15 points over Go and the stop line was a gain
under 5. The gain was 0. By the rule set beforehand, that result says to stop
the language and keep the Go profile.

The rows without tests are not the gate's measure. They show where the two
differ: AGL's checker stops more by itself, and a thorough test suite with
Go's strict profile closes the gap.

The owner chose to change the language and run the gate again instead of
stopping. The changes are access types such as `FsRead`, capability types, a
capability for calls into C, stricter rules for dropped errors, and
[`agl oracle-diff`](toolchain/oracle-diff.md). The second run uses a new list
of mistakes and the same two lines, and reports Rust, Blood and MoonBit beside
AGL and Go. It is not measured yet.

Limits:

- The mistakes are not published, because a public list cannot be used
  again. The counts cannot be reproduced from this repository.
- One project wrote the mistakes, both programs and Go's eight tools.
- Four parts of the gate were never run: the time a person takes to review a
  change, the mistakes a reviewer misses, the correct changes that AGL's
  tools reject, and planted breaks of a capability rule. No person reviewed
  anything.
- The changes made since were designed after the first list was seen. Only
  a new list can measure them.

## What has not been measured { #not-measured }

- A person writing AGL, or reviewing it.
- A model of another vendor.
- A program larger than the billing engine, or one with dependencies.
- Rust, Blood and MoonBit in the review gate. The second run reports them,
  and until it does nothing on this site compares AGL with Blood or MoonBit.
- Whether `agl oracle-diff` changes what a reviewer catches.

## Look it up

- [Status](status.md): what is built.
- [Language specification](spec/index.md): the normative text of the language.
- [Compared with Go and Rust](language/compare/index.md): the same programs
  in three languages, with what AGL gives up.
- [Implementation decisions](https://github.com/koblas/aglet/blob/main/docs/decisions.md):
  the pass and stop lines as ruled, and the outcome of each gate.
