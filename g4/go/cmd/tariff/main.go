// Command tariff is a usage billing engine. See g3/reference/SPEC.md.
package main

import (
	"context"
	"os"

	"tariff/internal/app"
	"tariff/internal/world"
)

func main() {
	os.Exit(app.Run(context.Background(), world.Disk{}, os.Args[1:], os.Stdout, os.Stderr))
}
