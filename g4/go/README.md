# tariff in strict Go

`g3/go`, the Go version of the Gate 3 reference program, brought up to the
strict Go profile for Gate 4. The output is the same. It uses the standard
library only.

    go build -o tariff ./cmd/tariff
    go test ./...
    python3 ../../g3/reference/check.py ./tariff
    ../gate.sh

`cmd/tariff` is the entry point, and `internal/` has a package for each module
that the spec, [`../../g3/reference/SPEC.md`](../../g3/reference/SPEC.md), names.
`dataset` holds an input that passed its checks, and `datatest` builds one from
text for the tests. The profile added `world` (the file system, which main hands
in), `task` (goroutines that cannot outlive their caller), `never` (the end of a
switch that names every case) and `leaktest`.

[`../goprofile/README.md`](../goprofile/README.md) has the rules.
