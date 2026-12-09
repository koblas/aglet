package g1task

import "sort"

type Span struct {
	Start int
	End   int
}

func ToMinutes(hour int, minute int) int {
	return hour*60 + minute
}

func Overlap(start int, end int, otherStart int, otherEnd int) int {
	return max(min(end, otherEnd)-max(start, otherStart), 0)
}

func Conflicts(meetings []Span, start int, end int) int {
	count := 0
	for _, m := range meetings {
		if Overlap(start, end, m.Start, m.End) > 0 {
			count++
		}
	}
	return count
}

func FreeSlots(meetings []Span, dayStart int, dayEnd int, minLength int) []Span {
	sorted := append([]Span(nil), meetings...)
	sort.SliceStable(sorted, func(i, j int) bool { return sorted[i].Start < sorted[j].Start })
	var slots []Span
	cursor := dayStart
	for _, m := range sorted {
		if upTo := min(m.Start, dayEnd); m.Start > cursor && upTo-cursor >= minLength {
			slots = append(slots, Span{cursor, upTo})
		}
		cursor = max(cursor, m.End)
	}
	if dayEnd-cursor >= minLength {
		slots = append(slots, Span{cursor, dayEnd})
	}
	return slots
}

func BusyMinutes(meetings []Span, dayStart int, dayEnd int) int {
	busy := dayEnd - dayStart
	for _, slot := range FreeSlots(meetings, dayStart, dayEnd, 1) {
		busy -= slot.End - slot.Start
	}
	return busy
}
