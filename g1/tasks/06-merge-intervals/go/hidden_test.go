package g1task

import (
	"reflect"
	"testing"
)

func hiddenCheck(t *testing.T, input, want []Interval) {
	t.Helper()
	got := Merge(input)
	if len(got) == 0 && len(want) == 0 {
		return
	}
	if !reflect.DeepEqual(got, want) {
		t.Errorf("Merge(%v) = %v, want %v", input, got, want)
	}
}

func hiddenCheckCovered(t *testing.T, input []Interval, want int) {
	t.Helper()
	if got := Covered(input); got != want {
		t.Errorf("Covered(%v) = %d, want %d", input, got, want)
	}
}

func TestOverlapping(t *testing.T) {
	hiddenCheck(t, []Interval{{1, 3}, {2, 6}, {8, 10}, {15, 18}}, []Interval{{1, 6}, {8, 10}, {15, 18}})
}

func TestTouchingMergeAndAdjacentDoNot(t *testing.T) {
	hiddenCheck(t, []Interval{{1, 3}, {3, 5}}, []Interval{{1, 5}})
	hiddenCheck(t, []Interval{{1, 2}, {3, 4}}, []Interval{{1, 2}, {3, 4}})
}

func TestUnsortedInput(t *testing.T) {
	hiddenCheck(t, []Interval{{5, 7}, {1, 2}, {3, 4}}, []Interval{{1, 2}, {3, 4}, {5, 7}})
}

func TestContainedAndRepeated(t *testing.T) {
	hiddenCheck(t, []Interval{{1, 10}, {2, 3}, {4, 5}, {1, 10}}, []Interval{{1, 10}})
}

func TestChainThroughOthers(t *testing.T) {
	hiddenCheck(t, []Interval{{1, 4}, {6, 9}, {3, 7}}, []Interval{{1, 9}})
}

func TestEmptyAndDropped(t *testing.T) {
	hiddenCheck(t, []Interval{}, nil)
	hiddenCheck(t, []Interval{{3, 1}}, nil)
	hiddenCheck(t, []Interval{{3, 1}, {0, 0}}, []Interval{{0, 0}})
	hiddenCheck(t, []Interval{{5, 5}, {5, 5}}, []Interval{{5, 5}})
}

func TestNegativeBounds(t *testing.T) {
	hiddenCheck(t, []Interval{{-5, -1}, {4, 6}, {-2, 2}}, []Interval{{-5, 2}, {4, 6}})
}

func TestCovered(t *testing.T) {
	hiddenCheckCovered(t, []Interval{{1, 3}, {2, 6}, {8, 10}}, 9)
	hiddenCheckCovered(t, []Interval{}, 0)
	hiddenCheckCovered(t, []Interval{{3, 1}}, 0)
	hiddenCheckCovered(t, []Interval{{-2, 2}, {2, 2}}, 5)
}
