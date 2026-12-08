package g1task

import (
	"reflect"
	"testing"
	"time"
)

// hiddenDrain receives until ch is closed; a channel left open fails the test.
func hiddenDrain(t *testing.T, ch <-chan int) []int {
	t.Helper()
	var got []int
	for {
		select {
		case n, ok := <-ch:
			if !ok {
				return got
			}
			got = append(got, n)
		case <-time.After(2 * time.Second):
			t.Fatalf("the channel was never closed; received %v", got)
		}
	}
}

func hiddenEqual(t *testing.T, got, want []int) {
	t.Helper()
	if len(got) == 0 && len(want) == 0 {
		return
	}
	if !reflect.DeepEqual(got, want) {
		t.Errorf("got %v, want %v", got, want)
	}
}

func hiddenOddSquares(n int) (int, bool) {
	if n%2 == 0 {
		return 0, false
	}
	return n * n, true
}

func hiddenEvensTimesTen(n int) (int, bool) {
	if n%2 != 0 {
		return 0, false
	}
	return n * 10, true
}

func hiddenSame(n int) (int, bool) { return n, true }

func hiddenNone(n int) (int, bool) { return 0, false }

func hiddenPlusOne(n int) (int, bool) { return n + 1, true }

// hiddenRun calls RunPipeline, failing the test if it does not return.
func hiddenRun(t *testing.T, items []int, step func(int) (int, bool)) []int {
	t.Helper()
	result := make(chan []int, 1)
	go func() { result <- RunPipeline(items, step) }()
	select {
	case got := <-result:
		return got
	case <-time.After(2 * time.Second):
		t.Fatalf("RunPipeline(%v) never returned", items)
		return nil
	}
}

func TestProduceSendsThenCloses(t *testing.T) {
	out := make(chan int, 8)
	Produce([]int{1, 2, 3}, out)
	hiddenEqual(t, hiddenDrain(t, out), []int{1, 2, 3})
}

func TestProduceNothing(t *testing.T) {
	out := make(chan int, 8)
	Produce(nil, out)
	hiddenEqual(t, hiddenDrain(t, out), nil)
}

func TestTransformFiltersAndCloses(t *testing.T) {
	in := make(chan int, 8)
	out := make(chan int, 8)
	for _, n := range []int{1, 2, 3, 4} {
		in <- n
	}
	close(in)
	Transform(in, out, hiddenEvensTimesTen)
	hiddenEqual(t, hiddenDrain(t, out), []int{20, 40})
}

func TestPipelineOddSquares(t *testing.T) {
	hiddenEqual(t, hiddenRun(t, []int{1, 2, 3, 4, 5, 6, 7, 8, 9, 10}, hiddenOddSquares), []int{1, 9, 25, 49, 81})
}

func TestPipelineKeepsOrder(t *testing.T) {
	hiddenEqual(t, hiddenRun(t, []int{5, 4, 3}, hiddenSame), []int{5, 4, 3})
}

func TestPipelineEmpty(t *testing.T) {
	hiddenEqual(t, hiddenRun(t, nil, hiddenSame), nil)
	hiddenEqual(t, hiddenRun(t, []int{1, 2, 3}, hiddenNone), nil)
}

func TestPipelineManyItems(t *testing.T) {
	var items, want []int
	for i := 0; i < 50; i++ {
		items = append(items, i)
		want = append(want, i+1)
	}
	hiddenEqual(t, hiddenRun(t, items, hiddenPlusOne), want)
}
