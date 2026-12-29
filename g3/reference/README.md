# The Gate 3 reference program

Gate 3 asks whether a model can change a real-size AGL program as cheaply as the same program in Go,
and Gate 4 reuses that program. The program is `tariff`, a usage billing engine. This directory holds
its spec. The versions are in [`../agl`](../agl), [`../go`](../go) and [`../rust`](../rust), and the change
tasks in [`../tasks`](../tasks/README.md).

| File | What it is |
| --- | --- |
| `SPEC.md` | All a model gets to write a version, with the two below |
| `sample/` | Nine inputs, 139 command lines and what each must give |
| `check.py` | Runs a version against `sample/` |
| `README.md` | Why this program, and what is open. Not for the model that writes a version |

## Candidates

| Program | For | Against |
| --- | --- | --- |
| **Usage billing engine**: catalog, accounts and metered usage in; invoices, journal and reports out | A field runs from the input text through types, rules and several outputs. Many closed sets of kinds. The rules are full of dates, bounds and values that may be missing. Reading many files gives real concurrent work | The rules must be learned before a change can be judged. Gate 1 has small tasks near it (inventory, receipt) |
| **Build runner**: a file of steps in, an order, a cache and a simulated run on N workers out | The strongest concurrency. Errors that spread through a graph | Few kinds of record, so little room for "add a field through every layer". Without real processes most of it is a simulation |
| **Query tool**: a small SQL over text tables | The strongest sum types. Easy to restructure | Input and output only at the edges, no natural concurrency. Models have seen many of these, which hides what a language adds |

The billing engine is recommended, as the only one with room for all five kinds of change task and all
six kinds of planted mistake.

## Room for the tasks

Places in the spec, not tasks. The tasks are in [`../tasks`](../tasks/README.md).

| Gate 3 task | Room |
| --- | --- |
| Add a field through every layer | 15 kinds of input record; a value passes 4 to 8 modules from text to output |
| Change a public signature | 32 modules, most called by several others |
| Add a case to a sum type | 10 closed sets: commands, events, price models, coupon kinds and scopes, line kinds, reports, filter operators, kinds of cell, problems |
| Fix a bug from a failing test | Every rule shows in the output of a command |
| Restructure behind unchanged tests | `check.py` sees only the command line, so it holds through any restructuring |

| Gate 4 mistake | Room |
| --- | --- |
| A missed case | The closed sets above |
| A dropped error | Reading, writing and closing files; stages of checks; one failed file among many |
| I/O where none is allowed | Only `source`, `app` and the entry point may do I/O |
| A race | Workers add to one set of counts while they read |
| An off-by-one | Segments, trials, tiers, buckets, coupon months, wrapping |
| A missing value | A region without tax, a subscription without an end, optional fields, a month without an invoice |

The plan's comparison of capabilities with effects, "add I/O to one deep function", has `pricing`: it is
pure and sits under `rating`, `invoice`, `ledger` and `app`.

## Can AGL build it today

Yes, as far as tried on 29 December 2026 at `d95423cf`: a throwaway package of 36 modules passed
`agl check`, `agl test` and `agl build --release`, and the built program ran on `sample/year`. It listed
and read the usage files with `task.each` and a limit, added to one `Locked` count from the workers,
made directories, wrote and replaced files, logged to standard error and ended with status 1. Modules
for the record format, money and the price models were written in full. Nothing that blocks the spec was found.

Limits found, and how the spec meets them:

| Limit in AGL | In the spec |
| --- | --- |
| `main` can end only with status 0 or 1 | No other status is asked for |
| An error that leaves `main` is followed by a return trace on standard error | Only the `error: ` line counts |
| `agl test` runs in a simulated world and cannot read `sample/` from the disk | `check.py` runs the samples from outside, for every language |
| `io.log` writes JSON lines | The wording of `--verbose` is free |
| `fs.make_dir` makes one level | None needed |
| The standard library has no calendar, no CSV and, in Rust, no JSON | The program has its own, small ones, in every language |

## How far to trust it

- The expected files of the first five inputs come from a throwaway model of the spec in Python, by
  the session that wrote the spec. A second reader, Claude Fable 5.2, accepted by the owner, then
  wrote a model of its own from the spec alone: it gave the same bytes but for one wording, where the
  spec was at fault. The other four inputs are the second reader's, for rules that the first five
  let a wrong version pass. Both models give the same on all nine but for one command: of two
  options at fault, the first model names the one that stands first. When a version and a sample
  differ, look at the spec before blaming the version.
- The size is an estimate. The three modules written in AGL took 213 lines, against 1.4 of the 27 kB of
  the Python model that do the same. By that the whole is 3,000 to 4,000 lines of AGL without tests.
  The first version written will tell.

## Choices for the owner

1. **The program.** `tariff`, or one of the other two.
2. **One list of modules for all languages.** The spec names 32 modules and their jobs and leaves types
   and signatures free. That lets a task or a planted mistake mean the same in each version. It also
   takes some of the design from the model. The other way is to ask only for 20 or more.
3. **Shared counts.** The workers must add to one set of counts. It is there so that Gate 4 can plant a
   race. Many authors would add the counts up after the workers end.
4. **What counts as a line.** The spec reads "3,000 to 5,000 lines" as code without tests, blank lines
   and comments.
5. **Pure modules by rule.** The spec forbids I/O outside three modules. Go and Rust cannot check
   that, and AGL does. Gate 4 measures just this, so the rule must be the same for all.
6. **A second reader** for the spec and the samples. Done: the owner accepted Claude Fable 5.2,
   though it is of the same family as the writer.
