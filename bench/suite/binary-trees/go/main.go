// Binary trees: build and walk many complete trees, so the time is
// allocation and garbage collection. The size is the deepest tree.
package main

import (
	"fmt"
	"os"
	"strconv"
)

// A nil *Node is the leaf.
type Node struct {
	l, r *Node
}

func make_(depth int) *Node {
	if depth == 0 {
		return &Node{nil, nil}
	}
	return &Node{make_(depth - 1), make_(depth - 1)}
}

func check(t *Node) int {
	if t == nil {
		return 0
	}
	return 1 + check(t.l) + check(t.r)
}

func main() {
	n := 16
	if len(os.Args) > 1 {
		if v, err := strconv.Atoi(os.Args[1]); err == nil {
			n = v
		}
	}
	minDepth := 4
	maxDepth := n
	if n < minDepth+2 {
		maxDepth = minDepth + 2
	}
	sum := check(make_(maxDepth + 1))
	longLived := make_(maxDepth)
	for depth := minDepth; depth <= maxDepth; depth += 2 {
		iterations := 1
		for k := 0; k < maxDepth-depth+minDepth; k++ {
			iterations *= 2
		}
		nodes := 0
		for i := 0; i < iterations; i++ {
			nodes += check(make_(depth))
		}
		sum += nodes * depth
	}
	sum += check(longLived)
	fmt.Println(sum)
}
