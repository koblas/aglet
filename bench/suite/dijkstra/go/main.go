// Command dijkstra computes single-source shortest paths on a generated graph.
package main

import (
	"container/heap"
	"fmt"
	"math"
	"os"
	"strconv"
)

const (
	modP        = 1_000_000_007
	edgesPer    = 5
	unreachable = math.MaxInt64
)

type edge struct{ dst, weight int32 }

// graph is in compressed sparse row form: the edges of u are edges[start[u]:start[u+1]].
type graph struct {
	start []int32
	edges []edge
}

func (g graph) out(u int32) []edge { return g.edges[g.start[u]:g.start[u+1]] }

type rng struct{ x int64 }

func (g *rng) r(k int64) int64 {
	g.x = (g.x*1103515245 + 12345) % (1 << 31)
	return g.x * k >> 31
}

func buildGraph(random *rng, v int) graph {
	m := edgesPer * v
	sources := make([]int32, m)
	drawn := make([]edge, m)
	start := make([]int32, v+1)
	for i := range m {
		src := random.r(int64(v))
		dst := random.r(int64(v))
		w := random.r(1000)
		sources[i] = int32(src)
		drawn[i] = edge{dst: int32(dst), weight: int32(w + 1)}
		start[src+1]++
	}
	for u := range v {
		start[u+1] += start[u]
	}
	next := append([]int32(nil), start[:v]...)
	edges := make([]edge, m)
	for i, src := range sources {
		edges[next[src]] = drawn[i]
		next[src]++
	}
	return graph{start: start, edges: edges}
}

type item struct {
	dist int64
	node int32
}

// queue is a min-heap of items by distance, for container/heap.
type queue []item

func (q queue) Len() int           { return len(q) }
func (q queue) Less(i, j int) bool { return q[i].dist < q[j].dist }
func (q queue) Swap(i, j int)      { q[i], q[j] = q[j], q[i] }
func (q *queue) Push(x any)        { *q = append(*q, x.(item)) }

func (q *queue) Pop() any {
	old := *q
	last := old[len(old)-1]
	*q = old[:len(old)-1]
	return last
}

func shortestPaths(g graph, v int, source int32) []int64 {
	dist := make([]int64, v)
	for i := range dist {
		dist[i] = unreachable
	}
	dist[source] = 0
	q := &queue{{dist: 0, node: source}}
	for q.Len() > 0 {
		cur := heap.Pop(q).(item)
		if cur.dist > dist[cur.node] {
			continue // stale entry
		}
		for _, e := range g.out(cur.node) {
			if d := cur.dist + int64(e.weight); d < dist[e.dst] {
				dist[e.dst] = d
				heap.Push(q, item{dist: d, node: e.dst})
			}
		}
	}
	return dist
}

func main() {
	if len(os.Args) != 2 {
		fmt.Fprintln(os.Stderr, "usage: dijkstra N")
		os.Exit(2)
	}
	v, err := strconv.Atoi(os.Args[1])
	if err != nil || v < 1 || v > 1<<22 {
		fmt.Fprintln(os.Stderr, "dijkstra: N must be in 1..4194304")
		os.Exit(2)
	}

	g := buildGraph(&rng{x: 7}, v)
	var sum, missing, longest, hash int64
	for _, d := range shortestPaths(g, v, 0) {
		if d == unreachable {
			missing++
			hash = hash * 31 % modP
			continue
		}
		sum = (sum + d) % modP
		longest = max(longest, d)
		hash = (hash*31 + d + 1) % modP
	}
	fmt.Printf("dijkstra sum=%d unreachable=%d max=%d hash=%d\n", sum, missing, longest, hash)
}
