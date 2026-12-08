package g1task

import (
	"errors"
	"fmt"
	"testing"
	"time"
)

var hiddenErrCancelled = errors.New("cancelled")

type hiddenFakeClock struct {
	slept    time.Duration
	deadline time.Duration // 0: none
}

func (c *hiddenFakeClock) Sleep(d time.Duration) error {
	if c.deadline > 0 && c.slept+d >= c.deadline {
		c.slept = c.deadline
		return hiddenErrCancelled
	}
	c.slept += d
	return nil
}

// hiddenFailsUntil fails every attempt before good, which returns value.
func hiddenFailsUntil(good int, value int) func(int) (int, error) {
	return func(attempt int) (int, error) {
		if attempt < good {
			return 0, fmt.Errorf("fail %d", attempt)
		}
		return value, nil
	}
}

func hiddenCheck(t *testing.T, attempts int, op func(int) (int, error), value int, errText string, used int, slept time.Duration) {
	t.Helper()
	clock := &hiddenFakeClock{}
	gotValue, gotUsed, err := Retry(clock, attempts, op)
	if errText == "" {
		if err != nil || gotValue != value {
			t.Errorf("Retry = (%d, %v), want %d", gotValue, err, value)
		}
	} else if err == nil || err.Error() != errText {
		t.Errorf("Retry error = %v, want %q", err, errText)
	}
	if gotUsed != used {
		t.Errorf("Retry made %d attempts, want %d", gotUsed, used)
	}
	if clock.slept != slept {
		t.Errorf("Retry slept %v, want %v", clock.slept, slept)
	}
}

func TestFirstAttemptSucceeds(t *testing.T) {
	hiddenCheck(t, 3, hiddenFailsUntil(1, 7), 7, "", 1, 0)
}

func TestSucceedsOnTheThirdAttempt(t *testing.T) {
	hiddenCheck(t, 5, hiddenFailsUntil(3, 42), 42, "", 3, 3*time.Second)
}

func TestEveryAttemptFails(t *testing.T) {
	hiddenCheck(t, 4, hiddenFailsUntil(100, 0), 0, "fail 4", 4, 7*time.Second)
}

func TestOneAttemptNeverSleeps(t *testing.T) {
	hiddenCheck(t, 1, hiddenFailsUntil(2, 0), 0, "fail 1", 1, 0)
}

func TestSucceedsOnTheLastAttempt(t *testing.T) {
	op := func(attempt int) (int, error) {
		if attempt == 5 {
			return attempt * 10, nil
		}
		return 0, fmt.Errorf("attempt %d of 5", attempt)
	}
	hiddenCheck(t, 5, op, 50, "", 5, 15*time.Second)
}

func TestAFailedSleepStops(t *testing.T) {
	clock := &hiddenFakeClock{deadline: 5 * time.Second}
	_, _, err := Retry(clock, 10, hiddenFailsUntil(100, 0))
	if !errors.Is(err, hiddenErrCancelled) {
		t.Errorf("Retry error = %v, want the clock's error", err)
	}
	if clock.slept != 5*time.Second {
		t.Errorf("Retry slept %v, want 5s", clock.slept)
	}
}
