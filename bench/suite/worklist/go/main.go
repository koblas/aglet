// Work list: taking any one item out of a set, over and over. First a set of
// n items is emptied. Then 2n items are taken out of one about 70% full,
// which gets a new item each time. Then half of its items are removed in the
// order of a walk, and the rest are taken out. Every item is new, so what is
// left does not say which were taken: prints how many went, and a sum over
// them, in each part.
package main

import (
	"fmt"
	"os"
	"strconv"
)

type tally struct{ count, sum int }

func (t *tally) add(item int) {
	t.count++
	t.sum = (t.sum + item%1000003*(item%65521)) % 1000000007
}

// No value comes twice in 2147483648 steps.
func next(x int) int {
	return (x*1103515245 + 12345) % 2147483648
}

func pop(items map[int]struct{}) int {
	for item := range items {
		delete(items, item)
		return item
	}
	return 0
}

// Go has no pop, and one range over the map is how a program empties it: a
// new range for each item would search the emptied part again.
func drain(items map[int]struct{}) tally {
	var t tally
	for item := range items {
		delete(items, item)
		t.add(item)
	}
	return t
}

func main() {
	n := 1000000
	if len(os.Args) > 1 {
		if v, err := strconv.Atoi(os.Args[1]); err == nil {
			n = v
		}
	}
	x := 42
	items := map[int]struct{}{}
	for i := 0; i < n; i++ {
		x = next(x)
		items[x] = struct{}{}
	}
	all := drain(items)

	busy := map[int]struct{}{}
	for i := 0; i < n*367/500; i++ {
		x = next(x)
		busy[x] = struct{}{}
	}
	var taken tally
	for i := 0; i < 2*n; i++ {
		taken.add(pop(busy))
		x = next(x)
		busy[x] = struct{}{}
	}
	half := len(busy) / 2
	for item := range busy {
		if half == 0 {
			break
		}
		half--
		delete(busy, item)
		taken.add(item)
	}
	rest := drain(busy)
	fmt.Printf("%d %d %d %d %d\n", all.count, all.sum, taken.count, rest.count, (taken.sum+rest.sum)%1000000007)
}
