// Package clock uses the clock, which Capslock calls safe.
package clock

import "time"

// Late reports whether it is late.
func Late() bool { return time.Now().Hour() > 22 } // want GP101
