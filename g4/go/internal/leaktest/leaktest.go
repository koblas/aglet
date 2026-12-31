// Package leaktest fails the tests of a package that leave a goroutine behind
// which nothing can wake any more.
package leaktest

import (
	"errors"
	"fmt"
	"io"
	"runtime/pprof"
	"strings"
	"testing"
)

var errNoProfile = errors.New("this version of Go has no goroutineleak profile")

// Main runs the tests and then looks for such goroutines. It returns the exit
// status, for a TestMain.
func Main(m *testing.M, out io.Writer) int {
	status := m.Run()
	if status != 0 {
		return status
	}
	leaks, err := find()
	if err == nil && leaks == "" {
		return 0
	}
	if _, writeErr := fmt.Fprintf(out, "goroutines that never end: %v\n%s\n", err, leaks); writeErr != nil {
		return 2
	}
	return 1
}

// find returns the stacks of the goroutines that are stuck for ever.
func find() (string, error) {
	profile := pprof.Lookup("goroutineleak")
	if profile == nil {
		return "", errNoProfile
	}
	var text strings.Builder
	if err := profile.WriteTo(&text, 1); err != nil {
		return "", fmt.Errorf("writing the profile: %w", err)
	}
	if strings.HasPrefix(text.String(), "goroutineleak profile: total 0") {
		return "", nil
	}
	return text.String(), nil
}
