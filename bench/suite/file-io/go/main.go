// Writes n lines, each a number from the suite's generator, to a file in
// the working directory through a buffered writer, reads it back line by
// line, then removes it. Prints the line count, the bytes read and a
// rolling hash of the numbers read.
package main

import (
	"bufio"
	"fmt"
	"io"
	"os"
	"strconv"
	"strings"
)

func next(x int) int {
	return (x*1103515245 + 12345) % 2147483648
}

func check(err error) {
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
}

func main() {
	n := 1000
	if len(os.Args) > 1 {
		if v, err := strconv.Atoi(os.Args[1]); err == nil {
			n = v
		}
	}
	path := "bench-file-io.tmp"
	f, err := os.Create(path)
	check(err)
	w := bufio.NewWriter(f)
	x := 42
	for i := 0; i < n; i++ {
		x = next(x)
		_, err = w.WriteString(fmt.Sprintf("%d\n", x))
		check(err)
	}
	check(w.Flush())
	check(f.Close())
	f, err = os.Open(path)
	check(err)
	r := bufio.NewReader(f)
	lines, bytes, h := 0, 0, 0
	for {
		line, err := r.ReadString('\n')
		if err == io.EOF && line == "" {
			break
		}
		if err != nil && err != io.EOF {
			check(err)
		}
		line = strings.TrimSuffix(line, "\n")
		lines++
		bytes += len(line) + 1
		v, perr := strconv.Atoi(line)
		if perr != nil {
			v = 0
		}
		h = (h*31 + v) % 1000000007
	}
	check(f.Close())
	check(os.Remove(path))
	fmt.Printf("%d %d %d\n", lines, bytes, h)
}
