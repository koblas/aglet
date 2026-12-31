package task_test

import (
	"context"
	"errors"
	"runtime"
	"slices"
	"sync/atomic"
	"testing"
	"testing/synctest"
	"time"

	"tariff/internal/task"
)

var errBoom = errors.New("boom")

func TestRunWaitsForEveryTask(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		var done atomic.Int64
		err := task.Run(t.Context(), 0, func(_ context.Context, s *task.Scope) error {
			for i := range 5 {
				s.Go(func(context.Context) error {
					time.Sleep(time.Duration(i) * time.Second)
					done.Add(1)
					return nil
				})
			}
			return nil
		})
		if err != nil || done.Load() != 5 {
			t.Errorf("got %v with %d tasks done, want nil with 5", err, done.Load())
		}
	})
}

func TestFirstErrorCancelsTheOthers(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		var cause error
		err := task.Run(t.Context(), 0, func(_ context.Context, s *task.Scope) error {
			s.Go(func(ctx context.Context) error {
				<-ctx.Done()
				cause = context.Cause(ctx)
				return ctx.Err()
			})
			s.Go(func(context.Context) error {
				time.Sleep(time.Second)
				return errBoom
			})
			return nil
		})
		if !errors.Is(err, errBoom) || !errors.Is(cause, errBoom) {
			t.Errorf("got %v and cause %v, want boom for both", err, cause)
		}
	})
}

func TestPanicBecomesAnError(t *testing.T) {
	err := task.Run(t.Context(), 0, func(_ context.Context, s *task.Scope) error {
		s.Go(func(context.Context) error { panic(errBoom) })
		return nil
	})
	var p *task.PanicError
	if !errors.As(err, &p) || !errors.Is(err, errBoom) || len(p.Stack) == 0 {
		t.Errorf("got %v, want a PanicError with a stack that wraps boom", err)
	}
}

func TestPanicOfTheBodyBecomesAnError(t *testing.T) {
	err := task.Run(t.Context(), 0, func(context.Context, *task.Scope) error { panic("body") })
	var p *task.PanicError
	if !errors.As(err, &p) || p.Value != "body" {
		t.Errorf("got %v, want the panic of the body", err)
	}
}

func TestGoexitIsAnError(t *testing.T) {
	err := task.Run(t.Context(), 0, func(_ context.Context, s *task.Scope) error {
		s.Go(func(context.Context) error {
			runtime.Goexit()
			return nil
		})
		return nil
	})
	if !errors.Is(err, task.ErrExited) {
		t.Errorf("got %v, want ErrExited", err)
	}
}

func TestLimit(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		var now, most atomic.Int64
		_, err := task.Map(t.Context(), 3, make([]int, 10), func(context.Context, int, int) (int, error) {
			most.Store(max(most.Load(), now.Add(1)))
			time.Sleep(time.Second)
			now.Add(-1)
			return 0, nil
		})
		if err != nil || most.Load() != 3 {
			t.Errorf("got %v with %d at once, want nil with 3", err, most.Load())
		}
	})
}

func TestLimitGivesUpWhenCancelled(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		ran := false
		err := task.Run(t.Context(), 1, func(_ context.Context, s *task.Scope) error {
			s.Go(func(context.Context) error {
				time.Sleep(time.Second)
				return errBoom
			})
			s.Go(func(ctx context.Context) error {
				ran = ctx.Err() == nil
				return nil
			})
			return nil
		})
		if !errors.Is(err, errBoom) || ran {
			t.Errorf("got %v, ran %v; want boom and no second task", err, ran)
		}
	})
}

func TestMapKeepsTheOrder(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		got, err := task.Map(t.Context(), 0, []int{3, 1, 2}, func(_ context.Context, i, n int) (int, error) {
			time.Sleep(time.Duration(n) * time.Second)
			return i*10 + n, nil
		})
		if want := []int{3, 11, 22}; err != nil || !slices.Equal(got, want) {
			t.Errorf("got %v, %v; want %v", got, err, want)
		}
	})
}

func TestGoAfterTheEndPanics(t *testing.T) {
	var kept *task.Scope
	if err := task.Run(t.Context(), 0, func(_ context.Context, s *task.Scope) error {
		kept = s
		return nil
	}); err != nil {
		t.Fatal(err)
	}
	defer func() {
		if recover() == nil {
			t.Error("Go on an ended scope did not panic")
		}
	}()
	if kept != nil {
		kept.Go(func(context.Context) error { return nil })
	}
}
