# G1 task set

The tasks gate G1 (#585) runs a model against, in AGL and in Go (#588, harness #589). 32 tasks in
four bands of 8:

| Band | Tasks | What it exercises |
| --- | --- | --- |
| 1 | 01–08 | Pure functions and data: strings, lists, maps, loops |
| 2 | 09–16 | Records, variants and errors: sum types, `Result`, error values |
| 3 | 17–24 | Simulated `Io`, tasks and channels: console, files, clock, concurrency |
| 4 | 25–32 | Wide calls (added for the argument-label experiment, #672): three or more parameters, several of one type, `Bool` flags, methods, closures with other arguments |

Run every check with `g1/check.py` (`-v` prints the failing output, a filter argument picks
tasks). It needs `go` on `PATH` and a built `target/debug/agl`.

## Layout

```
NN-name/
  prompt.md               what to build; the harness gives it to the model
  agl/
    agl.toml              given: the package the model works in
    src/solution.agl      reference solution (hidden)
    src/hidden_test.agl   hidden tests
  go/
    go.mod                given: module g1task
    world.go              given, band 3 only: the interfaces the Go code is handed
    solution.go           reference solution (hidden)
    hidden_test.go        hidden tests
```

**Given** files go into the model's workspace with the prompt. The **reference solution** and the
**hidden tests** never do. In AGL a file under `src/` that does not end in `_test.agl` is part
of the solution; in Go any `.go` file but `world.go` and `*_test.go` is.

## What the harness does (#589)

The harness is `g1/harness/` (its README has the loop in full).

1. Make an empty workspace outside this repository. Copy in `prompt.md`, with the section for the
   other language removed, and the given files of the language under test.
2. Let the model write its solution there, with `agl check` / `agl test` (or `go vet` /
   `go test`) on its own attempts, as ruled on #585.
3. To score: delete every test file the model wrote (`*_test.agl`, `*_test.go`), copy in
   `hidden_test.agl` as `src/hidden_test.agl` (or `hidden_test.go`), and run `agl test` (or
   `go test`). The task succeeds when every hidden test passes.

## Keeping the answers hidden

- `agl guide` prints `crates/agl/src/guide.md`, compiled in with `include_str!`; nothing under
  `g1/` is read by the toolchain, the conformance runner or the docs site (`mkdocs.yml` builds
  `docs/` only).
- The model sees only what the harness copies (step 1 above). It must not be given this
  repository, so the harness works in a scratch directory and never in a checkout.

## Writing a task

`prompt.md` is language-neutral prose: what to build, the rules, a few examples. It ends with an
`## AGL` and a `## Go` section, each a single fenced block holding the declarations the hidden
tests use: types in full, functions as signatures with no body. Nothing else of either language
is in the prompt. `g1/check.py` turns each block into a stub (`{ todo }`, `{ panic("todo") }`)
and checks that it compiles against the hidden tests and fails all of them.

- **Names.** AGL `snake_case`, Go `MixedCaps`: `top_words` is `TopWords`. A sum's variants are
  Go struct types implementing the sum's interface (with an unexported marker method); an error
  variant implements `error`.
- **AGL signatures must be legal AGL.** Parameters after `;` are labelled at every call; two
  positional parameters of one type are rejected, and so is an unlabelled `Bool`. The block
  shows the `;`, the labels and any `mut`.
- **Same behaviour, same vectors.** Write each test case once and transcribe it into both
  languages, in the same order. Hidden tests check results, not how they were reached.
- **Hidden names.** A hidden test shares the solution's module (AGL, which also forbids
  shadowing) or package (Go), so its own helpers, fakes and locals are named `hidden_…` /
  `hidden…`, where a solution's names cannot clash with them.
- **Language notes.** Anything said of one language only (a Go `world.go` interface, an AGL
  error path) goes in that language's section, above its fence, so the body stays neutral.
- **Parity traps; keep them out of tests:** non-ASCII text (AGL `len` counts scalars, Go
  counts bytes); negative `/` and `%` (both truncate, but say so if a test relies on it);
  overflow (AGL traps, Go wraps); map order (random in both: tests compare sorted results, and
  prompts fix the order of every returned list); float text; sort stability (ask for a total
  order).
- **Signature lines.** Keep each signature in the prompt's blocks on one line, or break it only
  before `->`; `g1/check.py` finds where a signature ends from that.
- **Band 4.** Every function the hidden tests call takes three or more parameters where the task
  allows, with several of one type, and the reference calls it from more than one place. A
  method goes in the AGL block as `fn Type.name(self, …)`, one signature per line. The prose of a band 4
  prompt names each function with its parameters unlabelled, for both languages, so a call
  quoted there (`to_minutes(9, 30)`) is not always AGL's call form: the signature block is.
- **Band 3.** AGL code takes `io: Io` (or one part: `console: Console`, `clock: Clock`) and the
  tests hand it `t.io`, scripted with `std.testing`. Go code takes the interfaces in the given
  `world.go`; the hidden tests implement them with fakes. Time is virtual on both sides: AGL's
  `t.io.elapsed()` and the Go fake clock's total of sleeps judge the same thing. Concurrency
  tests check results, never scheduling order.
- **No `post-g1` features:** no dependencies, `agl.lock`, `agl build`, foreign code or streaming
  HTTP.

## Status

Every task passes `g1/check.py`: 8 of 8 in each band. None is blocked. A task the checker or
interpreter wrongly rejects, with no idiomatic workaround, would be listed here with its issue.

| Task | Blocked on |
| --- | --- |
| none | |

What the hidden tests do not enforce, so a G1-5 reading of band 3 does not overclaim:

- 21: that at most `workers` calls run at once, or that tasks are used at all; a sequential
  loop passes.
- 22: that channel capacities are bounded; a buffer holding every item passes. A stage that
  never closes its output does fail (deadlock).
- 23: that `workers` worker tasks read jobs from a channel; a sequential loop passes.

Open items the set depends on, none of which blocks a task:

- #600: `agl guide` lacks much of what the tasks need, band 3 above all. Run G1-5 only after it.
- #601: a range-loop index cannot index a list (03, 05, 07 and 23 use `enumerate` or a `var`).
- #602: `sort_by` stability is unstated (01, 08 and 16 chain it for multi-key orders).
