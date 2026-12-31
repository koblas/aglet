# The Gate 4 pilot

Gate 4 asks whether AGL stops more mistakes before a person sees them than Go with strict lints does. This pilot
plants 20 mistakes in both versions of `tariff` (`g3/agl`, `g3/go`) and counts what the tools stop. It is there to
fix the method. It is not a gate run, and none of its mistakes may be used in one.

**Result, 31 December 2026: AGL stops 17 of 20 and Go stops 17 of 20.** The gate passes at 15 points or more in
AGL's favour, and under 5 points is its stop line. Go's side is provisional: it has the linters that exist, not yet
the eight new tools that the owner wants in its profile, so its number can still rise.

| Mistake | Kind | AGL stops it with | Go stops it with | Wrong samples, AGL and Go |
| --- | --- | --- | --- | --- |
| 01-cancel-ignored | missed case | check | tests, lint | not run and 26 |
| 02-minimum-not-summed | missed case | check | tests, lint | not run and 43 |
| 03-redeemed-twice | missed case | check | tests, lint | not run and 2 |
| 04-scope-in-default | missed case | tests | tests, lint | 21 and 21 |
| 05-write-ignored | dropped error | check | tests, lint | not run and 0 |
| 06-usage-dir-unreadable | dropped error | - | tests, lint | 0 and 0 |
| 07-bad-file-skipped | dropped error | - | tests | 1 and 1 |
| 08-print-in-pricing | I/O where none is allowed | check | lint | not run and 88 |
| 09-env-in-tax | I/O where none is allowed | check | - | not run and 0 |
| 10-clock-in-invoice | I/O where none is allowed | check | - | not run and 13 |
| 11-plain-shared-counts | race | check | race | not run and 0 |
| 12-shared-list | race | check | race | not run and 0 |
| 13-read-then-write | race | - | - | 0 and 0 |
| 14-tier-bound | off by one | tests | tests | 18 and 18 |
| 15-coupon-month | off by one | tests | tests | 18 and 18 |
| 16-line-number | off by one | tests | tests | 5 and 5 |
| 17-credit-last-day | off by one | tests | tests | 18 and 18 |
| 18-no-tax | missing value | check | tests | not run and 92 |
| 19-coupon-without-end | missing value | tests | tests | 36 and 36 |
| 20-month-without-invoice | missing value | check | tests, nilaway | not run and 2 |

"Wrong samples" counts the commands of `g3/reference/sample` whose result the mistake changes. It is not a tool:
it shows that the mistake is a fault, and the same one in both. `results.json` has each finding.

Where the two differ:

- **Without the tests, AGL stops more:** 11 by `agl check`, against 8 by the Go linters and NilAway.
- **Go leads on dropped errors.** `agl check` accepts `Err(_) => []` and `Err(_) => {}` (06, 07), and AGL's tests of
  unreadable files miss these two paths. Go has a test for each, and a linter for one. The two versions divide the
  reading differently, so 07 stands in `load` in AGL and in `source` in Go, where a test is closer to it.
- **AGL leads on I/O.** Go stops the print, not the environment variable or the clock (09, 10). Two of the eight
  tools to come are for these.
- **Neither stops a lost update** that takes the lock twice (13).

## What the pilot changes in the method

1. **A race needs many rounds.** One round of `go test -race` missed both races that Go can find. Run by itself, the
   test found them in 30 and 25 rounds of 100. `run.py` gives the packages with workers 100 rounds.
2. **Read why a tool stopped a mistake.** The first AGL text of 13 had a slip of the writer's, and the checker
   stopped the slip. The catalogue should name the finding expected for each mistake.
3. **Report the check and the tests apart.** The two versions have different tests (147 in AGL, 80 in Go), written in
   different sessions. A mistake that only a test stops says as much about the tests as about the language.
4. **Each mistake needs an input that shows it.** For six of them (05, 06, 09, 11, 12, 13) no sample changes in Go.
5. **Choose harder off-by-one mistakes.** Both sides' tests stopped all four, so they tell nothing apart.
6. **Clear the Go version of findings first.** It has 45 from the linters and 15 from NilAway before any mistake.
   The pilot counts only new ones, but a person would have to find those among the old.
7. **Take mistakes from real runs.** These 20 were made up by a Claude session that had read both programs. No second
   reader has confirmed the pairs yet, and the gate asks for both.

Not measured here: reviewers, review time, and how many correct changes AGL's tools reject.

## Running it

```bash
cargo build --release
go install go.uber.org/nilaway/cmd/nilaway@latest
python3 g4/pilot/run.py --agl target/release/agl --nilaway ~/go/bin/nilaway --out g4/pilot/results.json
```

It needs Go, golangci-lint 2 and clang, and takes about two minutes on four cores. `mistakes.py` holds the
mistakes, and `golangci.yml` the linters. Before planting, the Go copy gets the `//sumtype:decl` comments that the
sum-type linter needs. Versions used: Go 1.27.5, golangci-lint 2.14.0, NilAway `16dd99277211`, AGL at `f872b1f4`.
