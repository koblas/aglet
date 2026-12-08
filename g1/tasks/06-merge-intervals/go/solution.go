package g1task

import "sort"

type Interval struct {
	Low  int
	High int
}

func Merge(intervals []Interval) []Interval {
	sorted := []Interval{}
	for _, iv := range intervals {
		if iv.Low <= iv.High {
			sorted = append(sorted, iv)
		}
	}
	sort.Slice(sorted, func(i, j int) bool { return sorted[i].Low < sorted[j].Low })
	out := []Interval{}
	for _, iv := range sorted {
		if n := len(out); n > 0 && iv.Low <= out[n-1].High {
			if iv.High > out[n-1].High {
				out[n-1].High = iv.High
			}
			continue
		}
		out = append(out, iv)
	}
	return out
}

func Covered(intervals []Interval) int {
	total := 0
	for _, iv := range Merge(intervals) {
		total += iv.High - iv.Low + 1
	}
	return total
}
