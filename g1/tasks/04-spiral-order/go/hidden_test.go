package g1task

import (
	"reflect"
	"testing"
)

func hiddenCheck(t *testing.T, grid [][]int, want []int, wantOK bool) {
	t.Helper()
	got, ok := Spiral(grid)
	if ok != wantOK {
		t.Errorf("Spiral(%v) ok = %v, want %v", grid, ok, wantOK)
		return
	}
	if !ok || (len(got) == 0 && len(want) == 0) {
		return
	}
	if !reflect.DeepEqual(got, want) {
		t.Errorf("Spiral(%v) = %v, want %v", grid, got, want)
	}
}

func TestSquare(t *testing.T) {
	hiddenCheck(t, [][]int{{1, 2, 3}, {4, 5, 6}, {7, 8, 9}}, []int{1, 2, 3, 6, 9, 8, 7, 4, 5}, true)
}

func TestSquareOfFour(t *testing.T) {
	grid := [][]int{{1, 2, 3, 4}, {5, 6, 7, 8}, {9, 10, 11, 12}, {13, 14, 15, 16}}
	hiddenCheck(t, grid, []int{1, 2, 3, 4, 8, 12, 16, 15, 14, 13, 9, 5, 6, 7, 11, 10}, true)
}

func TestWide(t *testing.T) {
	grid := [][]int{{1, 2, 3, 4}, {5, 6, 7, 8}, {9, 10, 11, 12}}
	hiddenCheck(t, grid, []int{1, 2, 3, 4, 8, 12, 11, 10, 9, 5, 6, 7}, true)
	hiddenCheck(t, [][]int{{1, 2, 3, 4, 5}, {6, 7, 8, 9, 10}}, []int{1, 2, 3, 4, 5, 10, 9, 8, 7, 6}, true)
}

func TestTall(t *testing.T) {
	grid := [][]int{{1, 2, 3}, {4, 5, 6}, {7, 8, 9}, {10, 11, 12}}
	hiddenCheck(t, grid, []int{1, 2, 3, 6, 9, 12, 11, 10, 7, 4, 5, 8}, true)
}

func TestSingleRowColumnAndCell(t *testing.T) {
	hiddenCheck(t, [][]int{{1, 2, 3}}, []int{1, 2, 3}, true)
	hiddenCheck(t, [][]int{{1}, {2}, {3}}, []int{1, 2, 3}, true)
	hiddenCheck(t, [][]int{{7}}, []int{7}, true)
}

func TestEmpty(t *testing.T) {
	hiddenCheck(t, [][]int{}, []int{}, true)
	hiddenCheck(t, [][]int{{}, {}}, []int{}, true)
}

func TestRagged(t *testing.T) {
	hiddenCheck(t, [][]int{{1, 2}, {3}}, nil, false)
	hiddenCheck(t, [][]int{{1}, {2, 3}}, nil, false)
	hiddenCheck(t, [][]int{{1}, {}}, nil, false)
}

func TestRepeatedAndNegativeValues(t *testing.T) {
	hiddenCheck(t, [][]int{{0, -1}, {-1, 0}}, []int{0, -1, 0, -1}, true)
}
