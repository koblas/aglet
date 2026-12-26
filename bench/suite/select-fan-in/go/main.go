// Command bench runs the select-fan-in benchmark: eight producers, each with a
// channel of its own, and one collector that selects on all of them.
package main

import (
	"fmt"
	"os"
	"strconv"
	"sync"
	"time"
)

const (
	producers   = 8
	channelCap  = 16
	seedBase    = 1000
	hashMod     = 1_000_000_007
	waitTimeout = 10 * time.Second
)

// lcg is the benchmark's linear congruential generator; its value is the state.
type lcg uint64

func (g *lcg) next() uint64 {
	*g = (*g*1103515245 + 12345) % (1 << 31)
	return uint64(*g)
}

func fold(h, v uint64) uint64 {
	return (h*31 + v) % hashMod
}

// produce sends count generated values on out, then closes it.
func produce(out chan<- uint64, seed uint64, count int) {
	defer close(out)
	gen := lcg(seed)
	for range count {
		out <- gen.next()
	}
}

// collector fans in the producers' channels and accumulates the totals.
type collector struct {
	// inputs holds the producers' channels. An ended channel is set to nil,
	// which disables its select case.
	inputs [producers]<-chan uint64
	open   int

	messages int
	xor      uint64
	hashes   [producers]uint64
	timeouts int
}

// receive handles the outcome of a receive from producer i.
func (c *collector) receive(i int, v uint64, ok bool) {
	if !ok {
		c.inputs[i] = nil
		c.open--
		return
	}
	c.messages++
	c.xor ^= v
	c.hashes[i] = fold(c.hashes[i], v)
}

// run collects until every input channel has ended.
func (c *collector) run() {
	timer := time.NewTimer(waitTimeout)
	defer timer.Stop()

	for c.open > 0 {
		// Since Go 1.23 Reset discards any stale expiry, so no drain is needed.
		timer.Reset(waitTimeout)
		select {
		case v, ok := <-c.inputs[0]:
			c.receive(0, v, ok)
		case v, ok := <-c.inputs[1]:
			c.receive(1, v, ok)
		case v, ok := <-c.inputs[2]:
			c.receive(2, v, ok)
		case v, ok := <-c.inputs[3]:
			c.receive(3, v, ok)
		case v, ok := <-c.inputs[4]:
			c.receive(4, v, ok)
		case v, ok := <-c.inputs[5]:
			c.receive(5, v, ok)
		case v, ok := <-c.inputs[6]:
			c.receive(6, v, ok)
		case v, ok := <-c.inputs[7]:
			c.receive(7, v, ok)
		case <-timer.C:
			c.timeouts++
		}
	}
}

// hash combines the per-producer hashes in producer order.
func (c *collector) hash() uint64 {
	var h uint64
	for _, ph := range c.hashes {
		h = fold(h, ph)
	}
	return h
}

func parseN(args []string) (int, error) {
	if len(args) != 2 {
		return 0, fmt.Errorf("usage: bench N")
	}
	n, err := strconv.Atoi(args[1])
	if err != nil {
		return 0, fmt.Errorf("invalid N: %w", err)
	}
	if n < 1 {
		return 0, fmt.Errorf("invalid N: %d is less than 1", n)
	}
	return n, nil
}

func main() {
	n, err := parseN(os.Args)
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(2)
	}

	c := collector{open: producers}
	var wg sync.WaitGroup
	for i := range producers {
		ch := make(chan uint64, channelCap)
		c.inputs[i] = ch
		wg.Go(func() { produce(ch, uint64(seedBase+i), n*(producers+i)/producers) })
	}
	c.run()
	wg.Wait()

	fmt.Printf("select-fan-in messages=%d xor=%d hash=%d timeouts=%d\n",
		c.messages, c.xor, c.hash(), c.timeouts)
}
