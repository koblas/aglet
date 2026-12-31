package leaktest

import (
	"strings"
	"testing"
	"time"
)

func TestFind(t *testing.T) {
	if leaks, err := find(); err != nil || leaks != "" {
		t.Fatalf("nothing leaked, but got %q, %v", leaks, err)
	}
	leak()
	for range 100 { // until it has started and waits
		leaks, err := find()
		if err != nil {
			t.Fatal(err)
		}
		if strings.Contains(leaks, "leak.func1") {
			return
		}
		time.Sleep(time.Millisecond)
	}
	t.Error("the leak was not found")
}

func leak() {
	stuck := make(chan int)
	go func() { <-stuck }() //profile:allow GP401 the leak is what the test looks for
}
