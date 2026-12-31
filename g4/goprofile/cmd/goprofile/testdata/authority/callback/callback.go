// Package callback runs what it is given, and so reaches what that reaches.
package callback

// Run runs f.
func Run(f func()) { f() } // want GP101
