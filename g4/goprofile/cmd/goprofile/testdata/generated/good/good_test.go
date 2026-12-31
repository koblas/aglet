package good

import "testing"

// The test of the package runs together with the generated ones.
func TestHalf(t *testing.T) {
	if Half(4) != 2 {
		t.Error("wrong")
	}
}
