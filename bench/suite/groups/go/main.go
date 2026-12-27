// Groups: n generated events, each added to one of 1,000 lists held in a map
// and one of 1,000 sets held in a list, so the time is the change of a
// collection inside another. Prints the number of events in the lists, the
// number of distinct items in the sets, and a hash of every group.
package main

import (
	"fmt"
	"os"
	"strconv"
)

const size = 1000

type groups struct {
	seen  map[int][]int
	kinds []map[int]struct{}
	bias  int
}

func empty() *groups {
	g := &groups{seen: map[int][]int{}, bias: 7}
	for key := 0; key < size; key++ {
		g.seen[key] = nil
		g.kinds = append(g.kinds, map[int]struct{}{})
	}
	return g
}

func (g *groups) add(key, kind, item int) {
	g.seen[key] = append(g.seen[key], item+g.bias)
	g.kinds[kind][item] = struct{}{}
}

func next(x int) int {
	return (x*1103515245 + 12345) % 2147483648
}

func main() {
	n := 1000000
	if len(os.Args) > 1 {
		if v, err := strconv.Atoi(os.Args[1]); err == nil {
			n = v
		}
	}
	g := empty()
	x := 42
	for i := 0; i < n; i++ {
		x = next(x)
		key := x / 65536 % size
		x = next(x)
		kind := x / 65536 % size
		x = next(x)
		g.add(key, kind, x/65536%4096)
	}
	events, distinct, hash := 0, 0, 0
	for key := 0; key < size; key++ {
		list := g.seen[key]
		events += len(list)
		for _, item := range list {
			hash = (hash*31 + item) % 1000000007
		}
		items := g.kinds[key]
		distinct += len(items)
		for item := 0; item < 4096; item++ {
			if _, ok := items[item]; ok {
				hash = (hash*31 + item) % 1000000007
			}
		}
	}
	fmt.Printf("%d %d %d\n", events, distinct, hash)
}
