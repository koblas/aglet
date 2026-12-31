// Package printed reads a file when a value of it is printed.
package printed

import (
	"fmt"
	"os"
)

// Config is a setting.
type Config struct{}

func (Config) String() string { // want GP101
	b, _ := os.ReadFile("config")
	return string(b)
}

// Show shows c.
func Show(c Config) string { return fmt.Sprint(c) }
