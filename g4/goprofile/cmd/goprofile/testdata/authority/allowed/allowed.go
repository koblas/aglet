// Package allowed reads a file, as authority.toml says it may.
package allowed

import "os"

// Read reads a file.
func Read(name string) (string, error) {
	b, err := os.ReadFile(name)
	return string(b), err
}
