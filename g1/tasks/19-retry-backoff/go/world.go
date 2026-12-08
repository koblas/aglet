package g1task

import "time"

// Clock is the clock.
type Clock interface {
	// Sleep waits for d to pass. It fails when the wait is cut short.
	Sleep(d time.Duration) error
}
