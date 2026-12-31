package load_test

import (
	"os"
	"testing"

	"tariff/internal/leaktest"
)

func TestMain(m *testing.M) { os.Exit(leaktest.Main(m, os.Stderr)) }
