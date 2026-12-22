// Builds text from n words chosen by the suite's generator, eight to a
// line, splits it back into lines and words, upper-cases every word and
// joins it again. Prints the final length and a rolling hash of it.
package main

import (
	"fmt"
	"os"
	"strconv"
	"strings"
)

func next(x int) int {
	return (x*1103515245 + 12345) % 2147483648
}

func main() {
	n := 1000
	if len(os.Args) > 1 {
		if v, err := strconv.Atoi(os.Args[1]); err == nil {
			n = v
		}
	}
	vocab := []string{"alpha", "bravo", "charlie", "delta", "echo", "foxtrot", "golf", "hotel", "india", "juliet", "kilo", "lima", "mike", "november", "oscar", "papa"}
	x := 42
	var lines []string
	var line []string
	for i := 0; i < n; i++ {
		x = next(x)
		line = append(line, vocab[x/65536%16])
		if len(line) == 8 {
			lines = append(lines, strings.Join(line, " "))
			line = []string{}
		}
	}
	if len(line) > 0 {
		lines = append(lines, strings.Join(line, " "))
	}
	text := strings.Join(lines, "\n")
	var out []string
	for _, l := range strings.Split(text, "\n") {
		var up []string
		for _, w := range strings.Split(l, " ") {
			up = append(up, strings.ToUpper(w))
		}
		out = append(out, strings.Join(up, " "))
	}
	result := strings.Join(out, "\n")
	h := 0
	for _, c := range []rune(result) {
		h = (h*31 + int(c)) % 1000000007
	}
	fmt.Printf("%d %d\n", len([]rune(result)), h)
}
