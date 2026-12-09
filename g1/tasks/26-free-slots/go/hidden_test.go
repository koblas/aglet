package g1task

import (
	"reflect"
	"testing"
)

func hiddenDay() []Span {
	return []Span{
		{ToMinutes(13, 0), ToMinutes(14, 0)},
		{ToMinutes(9, 30), ToMinutes(10, 15)},
		{ToMinutes(10, 0), ToMinutes(11, 0)},
		{ToMinutes(16, 45), ToMinutes(18, 0)},
	}
}

func hiddenInt(t *testing.T, what string, got int, want int) {
	t.Helper()
	if got != want {
		t.Errorf("%s = %d, want %d", what, got, want)
	}
}

func hiddenOverlap(t *testing.T, start, end, otherStart, otherEnd int, want int) {
	t.Helper()
	if got := Overlap(start, end, otherStart, otherEnd); got != want {
		t.Errorf("Overlap(%d, %d, %d, %d) = %d, want %d", start, end, otherStart, otherEnd, got, want)
	}
}

func hiddenSlots(t *testing.T, meetings []Span, dayStart, dayEnd, minLength int, want []Span) {
	t.Helper()
	got := FreeSlots(meetings, dayStart, dayEnd, minLength)
	if len(got) == 0 && len(want) == 0 {
		return
	}
	if !reflect.DeepEqual(got, want) {
		t.Errorf("FreeSlots(%d, %d, %d) = %v, want %v", dayStart, dayEnd, minLength, got, want)
	}
}

func TestToMinutes(t *testing.T) {
	hiddenInt(t, "ToMinutes(0, 0)", ToMinutes(0, 0), 0)
	hiddenInt(t, "ToMinutes(9, 30)", ToMinutes(9, 30), 570)
	hiddenInt(t, "ToMinutes(30, 9)", ToMinutes(30, 9), 1809)
	hiddenInt(t, "ToMinutes(23, 59)", ToMinutes(23, 59), 1439)
}

func TestOverlap(t *testing.T) {
	hiddenOverlap(t, 540, 600, 570, 660, 30)
	hiddenOverlap(t, 570, 660, 540, 600, 30)
	hiddenOverlap(t, 540, 720, 600, 630, 30)
	hiddenOverlap(t, 600, 630, 540, 720, 30)
	hiddenOverlap(t, 540, 600, 540, 600, 60)
}

func TestOverlapOfSpansThatDoNotMeet(t *testing.T) {
	hiddenOverlap(t, 540, 600, 600, 660, 0)
	hiddenOverlap(t, 600, 660, 540, 600, 0)
	hiddenOverlap(t, 540, 560, 700, 800, 0)
	hiddenOverlap(t, 700, 800, 540, 560, 0)
}

func TestConflicts(t *testing.T) {
	hiddenInt(t, "Conflicts(day, 600, 610)", Conflicts(hiddenDay(), 600, 610), 2)
	hiddenInt(t, "Conflicts(day, 660, 780)", Conflicts(hiddenDay(), 660, 780), 0)
	hiddenInt(t, "Conflicts(day, 0, 1440)", Conflicts(hiddenDay(), 0, 1440), 4)
	hiddenInt(t, "Conflicts(day, 839, 1006)", Conflicts(hiddenDay(), 839, 1006), 2)
	hiddenInt(t, "Conflicts(day, 839, 1005)", Conflicts(hiddenDay(), 839, 1005), 1)
	hiddenInt(t, "Conflicts(day, 840, 1005)", Conflicts(hiddenDay(), 840, 1005), 0)
	hiddenInt(t, "Conflicts(nil, 0, 1440)", Conflicts(nil, 0, 1440), 0)
}

func TestFreeSlots(t *testing.T) {
	hiddenSlots(t, hiddenDay(), 540, 1020, 30, []Span{{540, 570}, {660, 780}, {840, 1005}})
	hiddenSlots(t, hiddenDay(), 540, 1020, 31, []Span{{660, 780}, {840, 1005}})
	hiddenSlots(t, hiddenDay(), 540, 1020, 121, []Span{{840, 1005}})
	hiddenSlots(t, hiddenDay(), 540, 1020, 166, nil)
}

func TestFreeSlotsAreCutToTheDay(t *testing.T) {
	hiddenSlots(t, hiddenDay(), 600, 900, 1, []Span{{660, 780}, {840, 900}})
	hiddenSlots(t, hiddenDay(), 480, 1200, 60, []Span{{480, 570}, {660, 780}, {840, 1005}, {1080, 1200}})
	hiddenSlots(t, hiddenDay(), 570, 660, 1, nil)
	hiddenSlots(t, hiddenDay(), 690, 750, 60, []Span{{690, 750}})
}

func TestFreeSlotsOfAnEmptyDay(t *testing.T) {
	hiddenSlots(t, nil, 540, 1020, 60, []Span{{540, 1020}})
	hiddenSlots(t, nil, 540, 1020, 481, nil)
}

func TestBusyMinutes(t *testing.T) {
	hiddenInt(t, "BusyMinutes(day, 540, 1020)", BusyMinutes(hiddenDay(), 540, 1020), 165)
	hiddenInt(t, "BusyMinutes(day, 0, 1440)", BusyMinutes(hiddenDay(), 0, 1440), 225)
	hiddenInt(t, "BusyMinutes(day, 600, 630)", BusyMinutes(hiddenDay(), 600, 630), 30)
	hiddenInt(t, "BusyMinutes(day, 660, 780)", BusyMinutes(hiddenDay(), 660, 780), 0)
	hiddenInt(t, "BusyMinutes(nil, 540, 1020)", BusyMinutes(nil, 540, 1020), 0)
}
