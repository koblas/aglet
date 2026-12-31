// Package lib starts goroutines in several ways.
package lib

import (
	"context"
	"sync"
	"time"

	"example/task"
)

// Run runs f.
func Run(ctx context.Context, f func()) {
	go f()      // want GP401
	go func() { // want GP401
		f()
	}()
	var wg sync.WaitGroup
	wg.Go(f)                  // want GP401
	time.AfterFunc(1, f)      // want GP401
	context.AfterFunc(ctx, f) // want GP401
	wg.Wait()
	task.Go(f)
	f()
}

//profile:allow GP401 there is nothing here to allow
func quiet() {}

//profile:allow GP401
func noReason(f func()) {
	go f() // want GP401
}

//profile:pur
func unknown() {}
