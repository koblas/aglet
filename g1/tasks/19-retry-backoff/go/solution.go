package g1task

import "time"

func Retry(clock Clock, attempts int, op func(attempt int) (int, error)) (int, int, error) {
	delay := time.Second
	for attempt := 1; ; attempt++ {
		value, err := op(attempt)
		if err == nil || attempt == attempts {
			return value, attempt, err
		}
		if err := clock.Sleep(delay); err != nil {
			return 0, attempt, err
		}
		delay *= 2
	}
}
