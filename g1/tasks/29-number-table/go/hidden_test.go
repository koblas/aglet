package g1task

import (
	"reflect"
	"testing"
)

func hiddenSquare(x int) int { return x * x }

func hiddenHill(x int) int { return 10*x - x*x }

func hiddenPoints(t *testing.T, from, to, step int, want []int) {
	t.Helper()
	got := Points(from, to, step)
	if len(got) == 0 && len(want) == 0 {
		return
	}
	if !reflect.DeepEqual(got, want) {
		t.Errorf("Points(%d, %d, %d) = %v, want %v", from, to, step, got, want)
	}
}

func hiddenSample(t *testing.T, f func(int) int, from, to, step int, want []Point) {
	t.Helper()
	got := Sample(f, from, to, step)
	if len(got) == 0 && len(want) == 0 {
		return
	}
	if !reflect.DeepEqual(got, want) {
		t.Errorf("Sample(f, %d, %d, %d) = %v, want %v", from, to, step, got, want)
	}
}

func hiddenCount(t *testing.T, keep func(int) bool, from, to, step int, want int) {
	t.Helper()
	if got := CountWhere(keep, from, to, step); got != want {
		t.Errorf("CountWhere(keep, %d, %d, %d) = %d, want %d", from, to, step, got, want)
	}
}

func hiddenFirst(t *testing.T, keep func(int) bool, from, to, step int, want int, wantOk bool) {
	t.Helper()
	got, ok := FirstWhere(keep, from, to, step)
	if ok != wantOk || (wantOk && got != want) {
		t.Errorf("FirstWhere(keep, %d, %d, %d) = %d, %v; want %d, %v", from, to, step, got, ok, want, wantOk)
	}
}

func hiddenHighest(t *testing.T, f func(int) int, from, to, step int, want Point, wantOk bool) {
	t.Helper()
	got, ok := Highest(f, from, to, step)
	if ok != wantOk || (wantOk && got != want) {
		t.Errorf("Highest(f, %d, %d, %d) = %v, %v; want %v, %v", from, to, step, got, ok, want, wantOk)
	}
}

func hiddenApply(t *testing.T, f func(int) int, x, times int, want int) {
	t.Helper()
	if got := ApplyTimes(f, x, times); got != want {
		t.Errorf("ApplyTimes(f, %d, %d) = %d, want %d", x, times, got, want)
	}
}

func TestPoints(t *testing.T) {
	hiddenPoints(t, 1, 5, 1, []int{1, 2, 3, 4, 5})
	hiddenPoints(t, 1, 10, 3, []int{1, 4, 7, 10})
	hiddenPoints(t, 1, 9, 3, []int{1, 4, 7})
	hiddenPoints(t, -4, 4, 4, []int{-4, 0, 4})
	if got := len(Points(3, 10, 1)); got != 8 {
		t.Errorf("len(Points(3, 10, 1)) = %d, want 8", got)
	}
	hiddenPoints(t, 7, 7, 2, []int{7})
	hiddenPoints(t, 8, 7, 1, nil)
}

func TestSample(t *testing.T) {
	hiddenSample(t, hiddenSquare, 1, 4, 1, []Point{{1, 1}, {2, 4}, {3, 9}, {4, 16}})
	hiddenSample(t, hiddenSquare, -2, 5, 3, []Point{{-2, 4}, {1, 1}, {4, 16}})
	hiddenSample(t, func(x int) int { return 2*x + 1 }, 0, 10, 5, []Point{{0, 1}, {5, 11}, {10, 21}})
	hiddenSample(t, hiddenSquare, 5, 1, 1, nil)
}

func TestCountWhere(t *testing.T) {
	even := func(x int) bool { return x%2 == 0 }
	hiddenCount(t, even, 1, 10, 1, 5)
	hiddenCount(t, even, 1, 10, 2, 0)
	hiddenCount(t, even, 2, 10, 4, 3)
	hiddenCount(t, func(x int) bool { return hiddenSquare(x) > 20 }, 0, 9, 3, 2)
	hiddenCount(t, func(x int) bool { return x > 0 }, 10, 1, 2, 0)
}

func TestFirstWhere(t *testing.T) {
	big := func(x int) bool { return hiddenSquare(x) > 50 }
	hiddenFirst(t, big, 1, 100, 1, 8, true)
	hiddenFirst(t, big, 1, 100, 5, 11, true)
	hiddenFirst(t, big, 1, 7, 1, 0, false)
	hiddenFirst(t, func(x int) bool { return x%7 == 0 }, 20, 30, 2, 28, true)
	hiddenFirst(t, func(x int) bool { return x == 3 }, 3, 2, 1, 0, false)
}

func TestHighest(t *testing.T) {
	hiddenHighest(t, hiddenHill, 0, 10, 1, Point{5, 25}, true)
	hiddenHighest(t, hiddenHill, 0, 10, 4, Point{4, 24}, true)
	hiddenHighest(t, hiddenHill, 6, 10, 2, Point{6, 24}, true)
	hiddenHighest(t, hiddenHill, 4, 6, 2, Point{4, 24}, true)
	hiddenHighest(t, func(x int) int { return 0 - x }, -3, 3, 1, Point{-3, 3}, true)
	hiddenHighest(t, func(x int) int { return x - x }, 2, 9, 1, Point{2, 0}, true)
	hiddenHighest(t, hiddenHill, 1, 0, 1, Point{}, false)
}

func TestApplyTimes(t *testing.T) {
	hiddenApply(t, func(x int) int { return x * 2 }, 1, 10, 1024)
	hiddenApply(t, func(x int) int { return x + 3 }, 10, 4, 22)
	hiddenApply(t, hiddenSquare, 3, 2, 81)
	hiddenApply(t, hiddenSquare, 2, 3, 256)
	hiddenApply(t, hiddenSquare, 7, 0, 7)
	hiddenApply(t, func(x int) int { return x + 1 }, 7, -2, 7)
}
