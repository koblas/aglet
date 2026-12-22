// Word count: make n words of two to four syllables from the generator and
// count them in a map, so the time is strings and the map. Prints the number
// of distinct words, then the most frequent word and its count (ties go to
// the smaller word).
package main

import (
	"fmt"
	"os"
	"strconv"
)

func main() {
	n := 1000000
	if len(os.Args) > 1 {
		if v, err := strconv.Atoi(os.Args[1]); err == nil {
			n = v
		}
	}
	syllables := []string{"ka", "to", "mi", "ra", "ne", "su", "lo", "pe", "di", "an", "ve", "qu", "zo", "ib", "et", "or"}
	x := 42
	counts := map[string]int{}
	for i := 0; i < n; i++ {
		x = (x*1103515245 + 12345) % 2147483648
		parts := 2 + x/65536%3
		word := ""
		for j := 0; j < parts; j++ {
			x = (x*1103515245 + 12345) % 2147483648
			word = word + syllables[x/65536%16]
		}
		counts[word] = counts[word] + 1
	}
	bestWord := ""
	best := 0
	for w, c := range counts {
		if c > best || c == best && w < bestWord {
			bestWord = w
			best = c
		}
	}
	fmt.Printf("%d %s %d\n", len(counts), bestWord, best)
}
