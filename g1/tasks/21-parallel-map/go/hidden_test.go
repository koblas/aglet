package g1task

import (
	"fmt"
	"reflect"
	"testing"
)

func hiddenDouble(n int) (int, error) {
	if n < 0 {
		return 0, fmt.Errorf("negative %d", n)
	}
	return n * 2, nil
}

func hiddenSquare(n int) (int, error) {
	return n * n, nil
}

func hiddenCheck(t *testing.T, items []int, workers int, f func(int) (int, error), want []int) {
	t.Helper()
	got, err := ParallelMap(items, workers, f)
	if err != nil {
		t.Fatalf("ParallelMap(%v, %d) failed: %v", items, workers, err)
	}
	if len(got) == 0 && len(want) == 0 {
		return
	}
	if !reflect.DeepEqual(got, want) {
		t.Errorf("ParallelMap(%v, %d) = %v, want %v", items, workers, got, want)
	}
}

func hiddenCheckErr(t *testing.T, items []int, workers int, want string) {
	t.Helper()
	_, err := ParallelMap(items, workers, hiddenDouble)
	if err == nil || err.Error() != want {
		t.Errorf("ParallelMap(%v, %d) error = %v, want %q", items, workers, err, want)
	}
}

func TestKeepsInputOrder(t *testing.T) {
	hiddenCheck(t, []int{1, 2, 3, 4, 5}, 2, hiddenSquare, []int{1, 4, 9, 16, 25})
}

func TestMoreWorkersThanItems(t *testing.T) {
	hiddenCheck(t, []int{3, 1, 2}, 10, hiddenDouble, []int{6, 2, 4})
}

func TestOneWorker(t *testing.T) {
	hiddenCheck(t, []int{5, 0, 7}, 1, hiddenDouble, []int{10, 0, 14})
}

func TestEmptyList(t *testing.T) {
	hiddenCheck(t, nil, 3, hiddenDouble, nil)
}

func TestFirstErrorInInputOrder(t *testing.T) {
	hiddenCheckErr(t, []int{1, -2, 3, -4}, 4, "negative -2")
	hiddenCheckErr(t, []int{1, 2, 3, -4}, 2, "negative -4")
	hiddenCheckErr(t, []int{-9}, 1, "negative -9")
}

func TestManyItems(t *testing.T) {
	items := []int{9, 8, 7, 6, 5, 4, 3, 2, 1, 0, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19}
	want := []int{81, 64, 49, 36, 25, 16, 9, 4, 1, 0, 100, 121, 144, 169, 196, 225, 256, 289, 324, 361}
	hiddenCheck(t, items, 3, hiddenSquare, want)
}
