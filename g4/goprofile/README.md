# goprofile: the strict Go profile

Gate 4 (Review) asks how many planted mistakes AGL's tools stop, and how many
Go's do. Go's side is the strict profile: every linter that exists and helps,
set strictly, and eight more tools that had to be written. This is all of it.
Whoever wrote it had not seen the mistakes, and a change to it after a run
makes that run void.

| Where | What |
| --- | --- |
| `g4/gate.sh` | The whole profile as one command, with an `rc=` line for each step |
| `g4/goprofile/` | The eight tools, one program |
| `g4/go/` | The Gate 3 program, brought up to the profile. Its output is that of `g3/go` |
| `g4/go/.golangci.yml`, `.go-arch-lint.yml` | The linters that exist, set strictly |
| `g4/go/authority.toml`, `profile.toml` | What each package may reach, and the settings of goprofile |

```
g4/gate.sh                              # all but the check of the change itself
g4/gate.sh --base origin/main           # and that
g4/gate.sh --base origin/main --vuln    # and govulncheck, which needs vuln.go.dev
(cd g4/go && go build -o /tmp/tariff ./cmd/tariff)
python3 g3/reference/check.py /tmp/tariff
```

It needs Go 1.27 and golangci-lint 2.14. It fetches the other tools, at fixed
versions, the first time.

`g3/go` stays as it was: Gate 3 is closed, and its re-check runs on that.

## The eight tools

`goprofile explain CODE` gives the rule with a wrong and a right example.

| Tool | Codes | What it stops |
| --- | --- | --- |
| 1 `authority` | GP101 to GP103 | A package that reaches files, network, clock, randomness, environment, processes, standard streams or unsafe code without a line in `authority.toml`, by any path of calls, through dependencies too. Also a grant that nothing uses |
| 2 `parameter` | GP201, GP202 | Authority taken from thin air (`os.Open`, `time.Now`, `&http.Client{}`) outside main and the world package |
| 3 `integrity` | GP301 to GP305 | A change that adds a suppression, deletes or weakens a test, drops a contract, or edits the configuration, unless it is signed off in a file outside the repository |
| 4 `tasks` | GP401 | A goroutine outside a task scope. `g4/go/internal/task` is the library of scopes |
| 5 `sums` | GP501 to GP504 | A sealed interface that is not declared as a sum, a nil sum, and an enum value that is none of its constants |
| 6 `purity` | GP601, GP602 | A function marked `//profile:pure` that is not, and an `Error` method with effects |
| 7 `boundary` | GP701, GP702 | An exported function that returns or keeps its caller's slice, map or pointer without a copy |
| 8 `contracts` | GP801 to GP805 | A contract that makes no sense, and an error that the `errors` comment leaves out. `goprofile test` builds `requires`, `ensures` and `errors` into the code, and runs a property test and a fuzz target for each contract |

The comments, before a declaration:

```go
//profile:requires n >= 0
//profile:ensures  r*2 == n
//profile:errors   ErrEmpty, *RangeError, f   // f: what the parameter f returns
//profile:pure
//profile:enum, //profile:notenum             // when the constants do not tell
//profile:parse                               // may convert to an enum
//profile:arbitrary                           // makes values for the generated tests
//profile:allow GP701 the reason              // tool 3 stops a new one
```

## The linters that exist

All run by `gate.sh`: golangci-lint with the 40 or so linters of
`.golangci.yml`, NilAway, checklocks, go-arch-lint, the race detector, and Go's
own goroutine leak profile in the packages that start tasks.

The profile also names tools that the gate leaves out: gorelease (the program
is no library), gremlins (it measures tests, and stops nothing), rapid (the
generated tests do its work) and goleak (Go's own profile does).

Where a rule taken whole would only make noise, the configuration narrows it
and says why next to it: main may make a context, tests may panic, and
`internal/never` may panic for the end of a switch that names every case.

## What it does not see

- **Authority.** Calls through reflection. A file or connection handed in as
  `io.Reader` is the giver's authority, on purpose.
- **Integrity.** A test that checks less with as many checks, inputs and
  expected values as before.
- **Boundary.** It asks for a copy of the slice itself, as `slices.Clone` makes.
  What the elements lead to may still be shared, and so may a slice inside a
  struct that is copied. Writing into a caller's slice is left to purity.
- **Errors.** What a task started with `Scope.Go` returns is not part of the set
  that is worked out for the function around it.
- **Purity.** A call through an interface that is not sealed counts as impure.
- **Generated tests.** None for generic functions, nor for parameters that
  nothing can make, such as an `fs.FS`; the checks in the code still run there.
  `goprofile test` names them.
- The tools load a module themselves and are no `go vet` plugins.

## Working on it

```
cd g4/goprofile && go vet ./... && go test ./...
```

`cmd/goprofile/testdata` has a module for each tool, with code that it must
report (`// want GP201`) beside code that it must not. The list of what gives
authority in the standard library is `internal/authority/std.txt`. It belongs to
one version of Go, and a test fails when it is out of date.
