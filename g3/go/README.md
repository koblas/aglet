# tariff in Go

The Go version of the Gate 3 reference program, written from
[`../reference/SPEC.md`](../reference/SPEC.md) and its samples. It uses the
standard library only.

    go build -o tariff ./cmd/tariff
    go test ./...
    python3 ../reference/check.py ./tariff

`cmd/tariff` is the entry point, and `internal/` has a package for each module
that the spec names. Two are added: `dataset` holds an input that passed its
checks, and `datatest` builds one from text for the tests.
