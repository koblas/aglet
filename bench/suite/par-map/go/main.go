// Command bench runs the par-map benchmark: a CPU-bound pure function mapped
// over a list on every core, then an ordered reduction of the results.
package main

import (
	"fmt"
	"os"
	"runtime"
	"strconv"
	"sync"
	"sync/atomic"
)

const (
	seed          = 7
	maxStart      = 1_000_000
	walksPerStart = 64
	hashMod       = 1_000_000_007

	// chunkSize is how many elements a worker claims at a time: small enough
	// to balance uneven costs, large enough to keep claiming cheap.
	chunkSize = 16
)

// lcg is the benchmark's linear congruential generator; its value is the state.
type lcg uint64

func (g *lcg) next() uint64 {
	*g = (*g*1103515245 + 12345) % (1 << 31)
	return uint64(*g)
}

// intn returns a value in [0, k), taken from the generator's high bits.
func (g *lcg) intn(k uint64) uint64 {
	return g.next() * k / (1 << 31)
}

func fold(h, v uint64) uint64 {
	return (h*31 + v) % hashMod
}

type result struct {
	steps uint64
	peak  uint64
}

// collatz walks from n >= 1 down to 1, returning the walk's length and peak.
func collatz(n uint64) result {
	r := result{peak: n}
	for n != 1 {
		if n%2 == 0 {
			n /= 2
		} else {
			n = 3*n + 1
			r.peak = max(r.peak, n)
		}
		r.steps++
	}
	return r
}

// walkRange sums the lengths and takes the largest peak of the walks from
// walksPerStart consecutive starts, beginning at s.
func walkRange(s uint64) result {
	var total result
	for n := s; n < s+walksPerStart; n++ {
		r := collatz(n)
		total.steps += r.steps
		total.peak = max(total.peak, r.peak)
	}
	return total
}

// parallelMap applies f to every element of in, using one worker per core, and
// returns the results in input order.
func parallelMap[T, R any](in []T, f func(T) R) []R {
	out := make([]R, len(in))
	var next atomic.Int64
	var wg sync.WaitGroup
	for range runtime.GOMAXPROCS(0) {
		wg.Go(func() {
			for {
				end := int(next.Add(chunkSize))
				start := end - chunkSize
				if start >= len(in) {
					return
				}
				end = min(end, len(in))
				for i := start; i < end; i++ {
					out[i] = f(in[i])
				}
			}
		})
	}
	wg.Wait()
	return out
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

	gen := lcg(seed)
	starts := make([]uint64, n)
	for i := range starts {
		starts[i] = gen.intn(maxStart) + 1
	}

	results := parallelMap(starts, walkRange)

	var total, peak, hash uint64
	for _, r := range results {
		total += r.steps
		peak = max(peak, r.peak)
		hash = fold(hash, r.steps)
		hash = fold(hash, r.peak%hashMod)
	}
	fmt.Printf("par-map items=%d steps=%d peak=%d hash=%d\n", n, total, peak, hash)
}
