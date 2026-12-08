package g1task

import "time"

func RunLimited(clock Clock, costs []time.Duration, perSecond int) ([]time.Duration, error) {
	start := clock.Now()
	var starts []time.Duration
	for i, cost := range costs {
		at := clock.Now().Sub(start)
		if i >= perSecond {
			if open := starts[i-perSecond] + time.Second; open > at {
				if err := clock.Sleep(open - at); err != nil {
					return nil, err
				}
				at = open
			}
		}
		starts = append(starts, at)
		if cost > 0 {
			if err := clock.Sleep(cost); err != nil {
				return nil, err
			}
		}
	}
	return starts, nil
}
