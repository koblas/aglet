// Package handed uses what it is handed, which is not authority of its own.
package handed

import "io"

// Write writes.
func Write(w io.Writer, s string) { _, _ = io.WriteString(w, s) }
