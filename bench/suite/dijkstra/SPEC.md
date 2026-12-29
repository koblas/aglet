# dijkstra: single-source shortest paths

Seed 7. A directed graph with `V = N` nodes numbered `0 .. N-1` and `5 * N` edges. `N <= 2^22`.

## Input

For each of the `5 * N` edges in turn, draw in order: `src = r(N)`, `dst = r(N)`, `w = r(1000)`. The
edge goes from `src` to `dst` with weight `w + 1` (1 to 1000). Self-loops and parallel edges occur
and are kept.

Build the whole graph first, then search.

## Computation

The shortest distance from node 0 to every node; node 0 has distance 0. Some nodes are unreachable.
Shortest distances are unique, so heap tie-breaks do not matter.

Use a binary heap: the standard library's priority queue, or your own if there is none. Lazy
deletion of stale entries and decrease-key are both fine. Complexity O((V + E) log V) time and
O(V + E) memory. No bucket queue or other integer-weight shortcut.

## Output

Visit nodes `0 .. N-1` in order. For a reachable node with distance `d`: `sum = (sum + d) mod P`,
`max` becomes the larger of `max` and `d`, and fold `d + 1` into `hash`. For an unreachable node:
add 1 to `unreachable` and fold `0` into `hash`. `sum` and `max` start at 0.

    dijkstra sum=<sum> unreachable=<unreachable> max=<max> hash=<hash>

Bounds: a distance is at most `1000 * N < 2^32`.

## Checks

N = 5:

    dijkstra sum=1609 unreachable=0 max=649 hash=20910114

Small N = 5000:

    dijkstra sum=11003310 unreachable=32 max=3786 hash=85514120

Full N = 1150000.
