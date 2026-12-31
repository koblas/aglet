// Package task runs work in goroutines that cannot outlive the call that
// started them. Every task takes a context and returns an error, and a panic
// in a task is an error for its parent instead of the end of the program.
//
// It is the one package of a program under the strict profile that may use the
// go statement.
package task

import (
	"context"
	"errors"
	"fmt"
	"runtime/debug"
	"sync"
)

// ErrExited is the error of a task that ended with runtime.Goexit, as
// testing.T.FailNow does.
var ErrExited = errors.New("task ended without returning")

// PanicError is a panic of a task.
type PanicError struct {
	Value any
	Stack []byte
	text  string
}

func (e *PanicError) Error() string { return "task panicked: " + e.text }

// Unwrap returns the value that the task panicked with, when it is an error.
func (e *PanicError) Unwrap() error {
	if err, ok := e.Value.(error); ok {
		return err
	}
	return nil
}

// Scope is a group of tasks. It is only valid inside the function given to Run.
type Scope struct {
	ctx   context.Context //nolint:containedctx // The scope lives only as long as the call that has the context.
	slots chan struct{}   // nil when there is no limit

	mu sync.Mutex
	// +checklocks:mu
	cancel context.CancelCauseFunc
	// +checklocks:mu
	idle *sync.Cond
	// +checklocks:mu
	tasks int
	// +checklocks:mu
	closed bool
	// err is the first failure.
	// +checklocks:mu
	err error
}

// Run calls body with a new scope, and returns when body and every task that it
// started have ended. The first error cancels the context of the others, and
// is the one returned. At most limit tasks run at once; 0 means no limit.
//
//profile:errors *PanicError, ErrExited, context.Canceled, context.DeadlineExceeded, body
func Run(ctx context.Context, limit int, body func(ctx context.Context, s *Scope) error) (err error) {
	inner, cancel := context.WithCancelCause(ctx)
	defer cancel(nil)
	s := &Scope{ctx: inner, cancel: cancel}
	s.mu.Lock()
	s.idle = sync.NewCond(&s.mu)
	s.mu.Unlock()
	if limit > 0 {
		s.slots = make(chan struct{}, limit)
	}
	// Deferred, so that the tasks have ended even when body leaves by Goexit.
	defer func() {
		s.mu.Lock()
		defer s.mu.Unlock()
		for s.tasks > 0 {
			s.idle.Wait()
		}
		s.closed = true
		//profile:allow GP804 it is the first error of body, of a task or of the context
		err = s.err
	}()
	s.protect(func() error { return body(inner, s) })
	return nil
}

// Go starts a task. When the scope is at its limit it waits for a place first,
// and gives up when the scope is cancelled: the task then does not run, and the
// scope already has the error that says why. A task of a scope with a limit
// must not start another one in the same scope, as both could wait for ever.
// Go panics when the scope has ended.
func (s *Scope) Go(f func(ctx context.Context) error) {
	s.mu.Lock()
	if s.closed {
		s.mu.Unlock()
		panic("task: Go called on a scope that has ended") //nolint:forbidigo // It is a defect of the caller, and Go has no result.
	}
	s.tasks++
	s.mu.Unlock()
	if s.slots != nil {
		select {
		case s.slots <- struct{}{}:
		case <-s.ctx.Done():
			s.fail(s.ctx.Err())
			s.done()
			return
		}
	}
	go func() {
		defer s.done()
		if s.slots != nil {
			defer func() { <-s.slots }()
		}
		s.protect(func() error { return f(s.ctx) })
	}()
}

func (s *Scope) done() {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.tasks--
	if s.tasks == 0 {
		s.idle.Broadcast()
	}
}

func (s *Scope) fail(err error) {
	if err == nil {
		return
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.err == nil {
		s.err = err
		s.cancel(err)
	}
}

// protect calls f and gives the scope its error. A panic ends here. A Goexit
// goes on once the deferred call has run, which cannot return an error then,
// so that is why this does not.
func (s *Scope) protect(f func() error) {
	err := ErrExited
	defer func() {
		if v := recover(); v != nil {
			err = &PanicError{Value: v, Stack: debug.Stack(), text: fmt.Sprint(v)}
		}
		s.fail(err)
	}()
	err = f()
}

// Map calls f for each item, at most limit at once, and returns the results in
// the order of the items. The first error cancels the others.
//
//profile:allow GP803 the tasks return what f does through the scope
//profile:errors *PanicError, ErrExited, context.Canceled, context.DeadlineExceeded, f
func Map[T, R any](ctx context.Context, limit int, items []T, f func(ctx context.Context, index int, item T) (R, error)) ([]R, error) {
	results := make([]R, len(items))
	err := Run(ctx, limit, func(ctx context.Context, s *Scope) error {
		for i, item := range items {
			if ctx.Err() != nil {
				return ctx.Err()
			}
			s.Go(func(ctx context.Context) error {
				r, err := f(ctx, i, item)
				results[i] = r
				return err
			})
		}
		return nil
	})
	if err != nil {
		return nil, err
	}
	return results, nil
}
