// A ring of 100 goroutines passes a token round n times through channels
// of capacity one, then a fan-out of goroutines each sums a slice of
// 100 * n generated numbers and sends the sum to a collector goroutine
// through a channel. Prints the token's last value and the fan-in sum.
package main

import (
	"fmt"
	"os"
	"strconv"
	"sync"
)

func next(x int) int {
	return (x*1103515245 + 12345) % 2147483648
}

// One goroutine of the ring: it passes each token on one further until the
// token reaches stop, then passes the stop on once and ends with it.
func hop(inbox <-chan int, outbox chan<- int, stop int) int {
	for v := range inbox {
		if v >= stop {
			outbox <- v
			return v
		}
		outbox <- v + 1
	}
	return 0
}

type node struct {
	from <-chan int
	to   chan<- int
}

// task.each: one goroutine per item, at most limit at once, results in
// input order.
func each[T any](items []T, f func(T) int, limit int) []int {
	out := make([]int, len(items))
	sem := make(chan struct{}, limit)
	var wg sync.WaitGroup
	for i, item := range items {
		sem <- struct{}{}
		wg.Add(1)
		go func() {
			defer wg.Done()
			out[i] = f(item)
			<-sem
		}()
	}
	wg.Wait()
	return out
}

func ring(n int) int {
	k := 100
	first := make(chan int, 1)
	var nodes []node
	inbox := first
	for i := 1; i < k; i++ {
		c := make(chan int, 1)
		nodes = append(nodes, node{inbox, c})
		inbox = c
	}
	nodes = append(nodes, node{inbox, first})
	first <- 0
	ends := each(nodes, func(nd node) int { return hop(nd.from, nd.to, k*n) }, 100)
	token := 0
	for _, e := range ends {
		token = max(token, e)
	}
	return token
}

func sumSlice(part []int, out chan<- int) int {
	s := 0
	for _, v := range part {
		s += v
	}
	out <- s
	return 0
}

func collect(inbox <-chan int, count int) int {
	total := 0
	for i := 0; i < count; i++ {
		total += <-inbox
	}
	return total
}

// The fan-out: one goroutine per slice of 1000 numbers, all started at
// once, each sending its sum to a collector goroutine through a channel.
func fan(n int) int {
	var data []int
	x := 42
	for i := 0; i < n; i++ {
		x = next(x)
		data = append(data, x)
	}
	width := 1000
	parts := (n + width - 1) / width
	var slices [][]int
	for p := 0; p < parts; p++ {
		slices = append(slices, data[p*width:min(p*width+width, n)])
	}
	ch := make(chan int, 16)
	done := make(chan int)
	go func() { done <- collect(ch, parts) }()
	each(slices, func(part []int) int { return sumSlice(part, ch) }, max(parts, 1))
	return <-done
}

func main() {
	n := 1000
	if len(os.Args) > 1 {
		if v, err := strconv.Atoi(os.Args[1]); err == nil {
			n = v
		}
	}
	token := ring(n)
	total := fan(n * 100)
	fmt.Printf("%d %d\n", token, total)
}
