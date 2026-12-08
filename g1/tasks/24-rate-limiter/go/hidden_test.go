package g1task

import (
	"errors"
	"reflect"
	"testing"
	"time"
)

var hiddenErrCancelled = errors.New("cancelled")

type hiddenFakeClock struct {
	start    time.Time
	elapsed  time.Duration
	deadline time.Duration // 0: none
}

func hiddenNewClock() *hiddenFakeClock {
	return &hiddenFakeClock{start: time.Date(2000, 1, 1, 0, 0, 0, 0, time.UTC)}
}

func (c *hiddenFakeClock) Now() time.Time { return c.start.Add(c.elapsed) }

func (c *hiddenFakeClock) Sleep(d time.Duration) error {
	if d <= 0 {
		return nil
	}
	if c.deadline > 0 && c.elapsed+d >= c.deadline {
		c.elapsed = c.deadline
		return hiddenErrCancelled
	}
	c.elapsed += d
	return nil
}

func hiddenMs(n int) time.Duration { return time.Duration(n) * time.Millisecond }

func hiddenCheck(t *testing.T, clock *hiddenFakeClock, costs []time.Duration, perSecond int, want []time.Duration, elapsed time.Duration) {
	t.Helper()
	got, err := RunLimited(clock, costs, perSecond)
	if err != nil {
		t.Fatalf("RunLimited(%v, %d) failed: %v", costs, perSecond, err)
	}
	if (len(got) != 0 || len(want) != 0) && !reflect.DeepEqual(got, want) {
		t.Errorf("RunLimited(%v, %d) = %v, want %v", costs, perSecond, got, want)
	}
	if clock.elapsed != elapsed {
		t.Errorf("RunLimited(%v, %d) took %v, want %v", costs, perSecond, clock.elapsed, elapsed)
	}
}

func TestInstantRequestsFillEachSecond(t *testing.T) {
	hiddenCheck(t, hiddenNewClock(), []time.Duration{0, 0, 0, 0, 0}, 2,
		[]time.Duration{0, 0, hiddenMs(1000), hiddenMs(1000), hiddenMs(2000)}, hiddenMs(2000))
}

func TestSlowRequestsWaitForTheWindow(t *testing.T) {
	hiddenCheck(t, hiddenNewClock(), []time.Duration{hiddenMs(300), hiddenMs(300), hiddenMs(300)}, 2,
		[]time.Duration{0, hiddenMs(300), hiddenMs(1000)}, hiddenMs(1300))
}

func TestTheWindowSlides(t *testing.T) {
	hiddenCheck(t, hiddenNewClock(), []time.Duration{0, 0, hiddenMs(400), 0, 0, 0}, 2,
		[]time.Duration{0, 0, hiddenMs(1000), hiddenMs(1400), hiddenMs(2000), hiddenMs(2400)}, hiddenMs(2400))
}

func TestALongRequestNeedsNoWait(t *testing.T) {
	hiddenCheck(t, hiddenNewClock(), []time.Duration{hiddenMs(1500), hiddenMs(200), 0}, 1,
		[]time.Duration{0, hiddenMs(1500), hiddenMs(2500)}, hiddenMs(2500))
}

func TestUnderTheLimit(t *testing.T) {
	hiddenCheck(t, hiddenNewClock(), []time.Duration{hiddenMs(100), hiddenMs(100), hiddenMs(100)}, 5,
		[]time.Duration{0, hiddenMs(100), hiddenMs(200)}, hiddenMs(300))
}

func TestNoRequests(t *testing.T) {
	hiddenCheck(t, hiddenNewClock(), nil, 3, nil, 0)
}

func TestOffsetsAreFromTheCall(t *testing.T) {
	clock := hiddenNewClock()
	clock.elapsed = hiddenMs(5000)
	hiddenCheck(t, clock, []time.Duration{hiddenMs(250), 0, 0}, 2,
		[]time.Duration{0, hiddenMs(250), hiddenMs(1000)}, hiddenMs(6000))
}

func TestAFailedSleepStops(t *testing.T) {
	clock := hiddenNewClock()
	clock.deadline = hiddenMs(1500)
	_, err := RunLimited(clock, []time.Duration{0, 0, 0}, 1)
	if !errors.Is(err, hiddenErrCancelled) {
		t.Errorf("RunLimited error = %v, want the clock's error", err)
	}
	if clock.elapsed != hiddenMs(1500) {
		t.Errorf("RunLimited took %v, want 1.5s", clock.elapsed)
	}
}
