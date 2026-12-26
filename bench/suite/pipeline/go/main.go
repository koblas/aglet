// Command pipeline mixes generated numbers on a worker pool joined by bounded channels.
package main

import (
	"fmt"
	"os"
	"strconv"
	"sync"
)

const (
	modP       = 1_000_000_007
	workers    = 8
	queueSize  = 16
	chunkSize  = 1000
	mixRounds  = 100
	modulus    = 1 << 31
	multiplier = 1103515245
)

type chunk struct {
	index  int
	values []int64
}

// produce sends n successive generator values in chunks, then closes work.
func produce(n int, work chan<- chunk) {
	defer close(work)
	x := int64(99)
	for index := 0; n > 0; index++ {
		values := make([]int64, min(n, chunkSize))
		for i := range values {
			x = (x*multiplier + 12345) % modulus
			values[i] = x
		}
		n -= len(values)
		work <- chunk{index, values}
	}
}

func mix(v int64) int64 {
	for k := int64(1); k <= mixRounds; k++ {
		v ^= v >> 15
		v = v * 739982445 % modulus
		v ^= v >> 12
		v = v * 695872825 % modulus
		v = (v + k) % modulus
	}
	return v
}

func work(in <-chan chunk, out chan<- chunk) {
	for c := range in {
		results := make([]int64, len(c.values))
		for i, v := range c.values {
			results[i] = mix(v)
		}
		out <- chunk{c.index, results}
	}
}

type totals struct {
	chunks, items, sum, xor, weighted int64
}

func collect(results <-chan chunk) totals {
	var t totals
	for c := range results {
		var s int64
		for _, v := range c.values {
			s = (s + v) % modP
			t.xor ^= v
		}
		t.chunks++
		t.items += int64(len(c.values))
		t.sum = (t.sum + s) % modP
		t.weighted = (t.weighted + int64(c.index+1)*s) % modP
	}
	return t
}

func run(n int) totals {
	queue := make(chan chunk, queueSize)
	results := make(chan chunk, queueSize)

	go produce(n, queue) // ends before the workers: they stop only once it closes queue

	var pool sync.WaitGroup
	for range workers {
		pool.Go(func() { work(queue, results) })
	}
	go func() {
		pool.Wait()
		close(results)
	}()

	return collect(results)
}

func main() {
	if len(os.Args) != 2 {
		fmt.Fprintln(os.Stderr, "usage: pipeline N")
		os.Exit(2)
	}
	n, err := strconv.Atoi(os.Args[1])
	if err != nil || n < 1 {
		fmt.Fprintln(os.Stderr, "pipeline: N must be a positive integer")
		os.Exit(2)
	}
	t := run(n)
	fmt.Printf("pipeline chunks=%d items=%d sum=%d xor=%d weighted=%d\n",
		t.chunks, t.items, t.sum, t.xor, t.weighted)
}
