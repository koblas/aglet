// The sieve of Eratosthenes over a slice of bool: indexed reads and writes
// into one large slice. Prints the count of primes up to n and their sum
// modulo 1000000007.
package main

import (
	"fmt"
	"os"
	"strconv"
)

func sieve(n int) (int, int) {
	composite := make([]bool, n+1)
	count := 0
	sum := 0
	for p := 2; p <= n; p++ {
		if !composite[p] {
			count++
			sum = (sum + p) % 1000000007
			for m := p * p; m <= n; m += p {
				composite[m] = true
			}
		}
	}
	return count, sum
}

func main() {
	n := 1000000
	if len(os.Args) > 1 {
		if v, err := strconv.Atoi(os.Args[1]); err == nil {
			n = v
		}
	}
	count, sum := sieve(n)
	fmt.Println(count, sum)
}
