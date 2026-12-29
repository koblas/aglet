// Command tariff is a usage billing engine. See g3/reference/SPEC.md.
package main

import (
	"os"

	"tariff/internal/app"
)

func main() {
	os.Exit(app.Run(os.Args[1:], os.Stdout, os.Stderr))
}
