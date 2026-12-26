// Command lru drives a least-recently-used cache with generated operations.
package main

import (
	"fmt"
	"iter"
	"os"
	"strconv"
)

const (
	modP     = 1_000_000_007
	capacity = 4096
)

type node[K comparable, V any] struct {
	key        K
	value      V
	prev, next *node[K, V]
}

// Cache is a fixed-capacity LRU cache: a map into a circular recency list.
type Cache[K comparable, V any] struct {
	capacity int
	nodes    map[K]*node[K, V]
	root     node[K, V] // sentinel: root.next is most recent, root.prev least
}

func NewCache[K comparable, V any](capacity int) *Cache[K, V] {
	c := &Cache[K, V]{capacity: capacity, nodes: make(map[K]*node[K, V], capacity)}
	c.root.prev, c.root.next = &c.root, &c.root
	return c
}

func (c *Cache[K, V]) Len() int { return len(c.nodes) }

func unlink[K comparable, V any](n *node[K, V]) {
	n.prev.next, n.next.prev = n.next, n.prev
}

func (c *Cache[K, V]) pushFront(n *node[K, V]) {
	n.prev, n.next = &c.root, c.root.next
	n.prev.next, n.next.prev = n, n
}

func (c *Cache[K, V]) touch(n *node[K, V]) {
	unlink(n)
	c.pushFront(n)
}

// Get returns the value for key and marks it most recently used.
func (c *Cache[K, V]) Get(key K) (V, bool) {
	n, ok := c.nodes[key]
	if !ok {
		var zero V
		return zero, false
	}
	c.touch(n)
	return n.value, true
}

// Put stores value under key and reports whether another entry was evicted.
func (c *Cache[K, V]) Put(key K, value V) (evicted bool) {
	if n, ok := c.nodes[key]; ok {
		n.value = value
		c.touch(n)
		return false
	}
	var n *node[K, V]
	if len(c.nodes) == c.capacity {
		n = c.root.prev // reuse the evicted node
		unlink(n)
		delete(c.nodes, n.key)
		evicted = true
	} else {
		n = new(node[K, V])
	}
	n.key, n.value = key, value
	c.pushFront(n)
	c.nodes[key] = n
	return evicted
}

// All yields the entries from most to least recently used.
func (c *Cache[K, V]) All() iter.Seq2[K, V] {
	return func(yield func(K, V) bool) {
		for n := c.root.next; n != &c.root; n = n.next {
			if !yield(n.key, n.value) {
				return
			}
		}
	}
}

type rng struct{ x int64 }

func (g *rng) r(k int64) int64 {
	g.x = (g.x*1103515245 + 12345) % (1 << 31)
	return g.x * k >> 31
}

func fold(h, v int64) int64 { return (h*31 + v) % modP }

func main() {
	if len(os.Args) != 2 {
		fmt.Fprintln(os.Stderr, "usage: lru N")
		os.Exit(2)
	}
	n, err := strconv.Atoi(os.Args[1])
	if err != nil || n < 1 {
		fmt.Fprintln(os.Stderr, "lru: N must be a positive integer")
		os.Exit(2)
	}

	g := &rng{x: 42}
	cache := NewCache[int64, int64](capacity)
	var hits, misses, evictions, sum, hash, order int64
	for range n {
		op := g.r(100)
		keys := int64(50000)
		if g.r(100) < 80 {
			keys = 3000
		}
		key := g.r(keys)
		if op < 40 {
			if cache.Put(key, g.r(1_000_000)) {
				evictions++
			}
		} else if value, ok := cache.Get(key); ok {
			hits++
			sum += value
			hash = fold(hash, value+1)
		} else {
			misses++
			hash = fold(hash, 0)
		}
	}
	for key, value := range cache.All() {
		order = fold(fold(order, key), value)
	}
	fmt.Printf("lru hits=%d misses=%d evictions=%d size=%d sum=%d hash=%d order=%d\n",
		hits, misses, evictions, cache.Len(), sum, hash, order)
}
