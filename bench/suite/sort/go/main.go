// Sort: fill a slice with n values from the generator and sort it with the
// standard library. The checksum weighs each value by its place.
package main

import (
	"fmt"
	"os"
	"slices"
	"strconv"
)

func main() {
	n := 1000000
	if len(os.Args) > 1 {
		if v, err := strconv.Atoi(os.Args[1]); err == nil {
			n = v
		}
	}
	x := 42
	xs := []int{}
	for i := 0; i < n; i++ {
		x = (x*1103515245 + 12345) % 2147483648
		xs = append(xs, x)
	}
	sorted := slices.Clone(xs)
	slices.Sort(sorted)
	sum := 0
	for i, v := range sorted {
		sum = (sum + v%1000003*(i%1000003)) % 1000003
	}
	fmt.Println(sum)
}
