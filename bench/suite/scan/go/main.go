// Scans a text by character position, as a hand-written tokenizer does. It
// makes two texts of 1,000 characters from the suite's generator, one ASCII
// and one with characters of two to four bytes, and goes over each n times
// in two ways: one character at a time, and the rest of the text at a time.
// Prints how many braces it found and a rolling hash of where. Go's strings
// have byte positions, so the texts are slices of runes.
package main

import (
	"fmt"
	"os"
	"slices"
	"strconv"
	"strings"
)

type found struct {
	count int
	hash  int
}

func next(x int) int {
	return (x*1103515245 + 12345) % 2147483648
}

func (f *found) add(at int) {
	f.count++
	f.hash = (f.hash*31 + at) % 1000000007
}

// makeText gives a text of size characters, each one of the 16 in vocab.
func makeText(vocab []string, size int, seed int) []rune {
	x := seed
	var parts []string
	for i := 0; i < size; i++ {
		x = next(x)
		parts = append(parts, vocab[x/65536%16])
	}
	return []rune(strings.Join(parts, ""))
}

func byCharacter(s []rune, f *found) {
	open := []rune("{")
	for i := 0; i < len(s); i++ {
		if slices.Equal(s[i:i+1], open) {
			f.add(i)
		}
	}
}

func byRest(s []rune, f *found) {
	shut := []rune("}")
	n := len(s)
	for i := 0; i < n; i++ {
		rest := s[i:n]
		if len(rest) >= len(shut) && slices.Equal(rest[:len(shut)], shut) {
			f.add(i)
		}
	}
}

func main() {
	n := 100
	if len(os.Args) > 1 {
		if v, err := strconv.Atoi(os.Args[1]); err == nil {
			n = v
		}
	}
	ascii := []string{"a", "b", "c", "d", "e", "f", "g", "h", "0", "1", " ", " ", ",", ":", "{", "}"}
	mixed := []string{"a", "é", "c", "ß", "日", "f", "本", "h", "𝄞", "1", " ", " ", "—", ":", "{", "}"}
	texts := [][]rune{makeText(ascii, 1000, 42), makeText(mixed, 1000, 43)}
	var f found
	for i := 0; i < n; i++ {
		for _, s := range texts {
			byCharacter(s, &f)
			byRest(s, &f)
		}
	}
	fmt.Printf("%d %d\n", f.count, f.hash)
}
