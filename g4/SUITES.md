# The two test suites test the same behaviours

Gate 4 compares AGL's tools with Go's on one program, written in both languages.
The tests are part of what stops a mistake. So a behaviour that only one suite
tests would count for a language when it says something about a test writer.

`g4/agl` and `g4/go` therefore each have a test for every behaviour that the
other one tests, module by module. Only tests changed.

| Suite | Tests before | Tests now |
| --- | --- | --- |
| `g4/agl`, from `agl test` (generated law tests included) | 147 | 243 |
| `g4/go`, `Test` functions (many are tables of cases) | 90 | 137 |

## How it was done

- The whole of both suites was read, and each input and expected value of one
  side was looked for on the other. What was missing was added, in both
  directions, with no weighing of which tests matter.
- A behaviour is what a caller sees for a kind of input. The same boundary with
  other numbers counts as the same behaviour. When in doubt the case was copied.
- Where the modules differ, the test stands where the behaviour lives. Go's
  alert reads the usage log by month, and in AGL the report does that, so that
  test is in AGL's `report`. AGL's `account.Book` is what Go's `load` builds.
- It was done without sight of Gate 4's mistakes or its pilot.

## What was added

| Module | To AGL | To Go |
| --- | --- | --- |
| account | the other kinds of record; order of problems; references of a change of seats; an account by id | seats out of range; a missing account; references of a change of plan; an event has no key |
| aging | both ends of every bucket and stage; an invoice of 0 | a payment that covers one invoice and part of the next; one a day too late; 0 days late |
| alert | usage of 0; one month only, by date, whatever the meter's aggregate (in `report`) | other meters |
| app | no arguments; two problems; problems before the account; an id with a space; history as CSV; no reminders; two letters | the sums that `bill` prints; empty files; tables; failures by account and invoice; one problem; a file in the way; a whole letter |
| calendar | text around a date; ends of the century; days of a month | 29 February 2000; more texts that are no date; every day of the century reads back |
| catalog | every kind of record; order of problems; more tiers; a region without tax | tiers with an allowance; keys and references; charges of a plan; regions |
| compare | order of `a-b/m` and `a/m`; no invoice in both months | tax; no invoice in the month before |
| digits, fields | ends of each type; order of problems | values of counts and flags; more texts that are no count |
| discount | no end; a discount of 0; a percentage is of the lines before discounts | each scope's base; nothing left |
| export | cells of a change and without a value | text without quotes; CSV without rows |
| filter | nesting; more mistakes and their positions | `<` and `>`; more mistakes |
| find | every field, at its boundary | an invoice without plans or tax; the whole table |
| history | every event's detail; trial; negative balance | events out of order in the file; a payment of 0 |
| invoice | trial; minimum for charged days; catalog order; fee of 0; tax after a discount | two plans in a month; plan of each line; extras last; exempt; a place of five digits |
| journal | several discounts; a minimum | extra lines; postings of 0 |
| ledger | credit from before the first invoice and from after the month; a month without an invoice; unrated usage by month | numbers by month; credit over several months; no invoices before the first event; unrated ids |
| load | skipped lines; order of problems; shared ids; repeats; the usage without its repeats; the first unreadable file | problems of all files; reuse across files; a change without a subscription; repeats in one file; events by date |
| money | more roundings, numbers and texts; the largest cost | more numbers and texts; every amount reads back |
| options | the other commands; more mistakes | the last `--jobs` counts; more mistakes |
| pricing | rounding tiers together; amounts at bounds | amounts, and not just steps |
| problem | the text of every flaw | files and lines in any order |
| rating | the day of the end; the last reading of a day; no usage | which readings count; less than the allowance |
| record | more lines and flaws; the end of a quoted text | more flaws |
| reminder | the whole warning and last letter | the table of late invoices |
| render | invoice without tax, credit and discount; `max`; every price step; two invoices in the sums | two plans in a month; graduated steps; a prorated allowance |
| report | a second input for all five | a second input for all five |
| source | byte order of names; `usage` as a file; the limit on files read at once; a directory in the way | reading a directory; a missing file |
| table | spaces at the end; rows without a header | widths; a table without rows |
| tax | a tax of 0; half a cent | the tax on nothing |
| timeline | trial over a change and in a new subscription; parts by month; the day of the end | the first charged day; a subscription of no days |
| usage | a missing id; the last day of a month | a sign; order of the fields; other accounts |
| wrap | no text; a line as long as the width | no word is lost |

## What only one side can test

- **Output that cannot be written** (Go, `app`). AGL's `Console.print` can end
  only in `Cancelled`, and `std.testing` has no way to make it fail.
- **The exit status and the `error: ` before a failure** (Go, `app`). In AGL
  they come from the runtime after `main` returns, which no unit test sees.
  AGL's tests check the failure and its text.
- **A journal that does not balance** (Go, `journal`). AGL works out the amount
  due from the others, so no test can build such an invoice.
- **Goroutines that never end, and `task`** (Go, `leaktest` and `task`). These
  are code of the Go program for what `std.task` does in AGL, and the tests of
  that are the compiler's. AGL's `source` tests do cover the limit and the order
  of the results through it.
- **Order laws of `Money`, `File` and `Problem`** (AGL, generated by
  `agl test`). Go compares plain integers. For problems, a Go test
  sorts shuffled lists instead.
