// Package task may start goroutines.
package task

// Go runs f.
func Go(f func()) { go f() }
