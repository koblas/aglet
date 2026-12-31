// Package datatest makes checked inputs for tests out of the text of their
// files, without touching the disk.
package datatest

import (
	"testing"
	"testing/fstest"

	"tariff/internal/dataset"
	"tariff/internal/load"
)

// Files returns a file system with the three input files.
func Files(catalog, accounts, usage string) fstest.MapFS {
	return fstest.MapFS{
		"catalog.txt":  {Data: []byte(catalog)},
		"accounts.txt": {Data: []byte(accounts)},
		"usage/a.txt":  {Data: []byte(usage)},
	}
}

// Load checks an input and fails the test when it has problems.
func Load(tb testing.TB, catalog, accounts, usage string) *dataset.Dataset {
	tb.Helper()
	data, _, err := load.Load(tb.Context(), Files(catalog, accounts, usage), 1, func(string) {})
	if err != nil {
		tb.Fatalf("loading the test input: %v", err)
	}
	return data
}
