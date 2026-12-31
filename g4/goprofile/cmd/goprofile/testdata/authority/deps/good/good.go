// Package good parses, and only that.
package good

import "strconv"

// Parse reads a number.
func Parse(s string) (int, error) { return strconv.Atoi(s) }
