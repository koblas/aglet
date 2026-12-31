package lib

import "testing"

func TestRun(t *testing.T) {
	go t.Log("x") // want GP401
}

func TestAllowed(t *testing.T) {
	go t.Log("x") //profile:allow GP401 the test needs one that nothing waits for
}
