# lru: least-recently-used cache

A cache from integer key to integer value, capacity `C = 4096`, that evicts the least recently used
entry. Seed 42. Starts empty.

## Operations

Do this N times. Draws, in order:

1. `op = r(100)`
2. `hot = r(100)`
3. `key = r(3000)` if `hot < 80`, else `key = r(50000)`
4. only if `op < 40`: `value = r(1000000)`

If `op < 40` it is a **put**(key, value):
- key present: replace its value and make it the most recently used. This is not an eviction.
- key absent: if the cache holds C entries, remove the least recently used one and add 1 to
  `evictions`; then insert the new entry as the most recently used.

Otherwise it is a **get**(key):
- key present: make it the most recently used, add 1 to `hits`, add its value to `sum` (a plain
  sum, no modulus) and fold `value + 1` into `hash`.
- key absent: add 1 to `misses` and fold `0` into `hash`. The cache does not change.

After the last operation, walk the cache from most to least recently used; for each entry fold the
key, then the value, into `order`.

## Complexity

Get and put O(1) amortized (hash map plus a recency list, or a standard ordered map with O(1)
move-to-end). No scan of the cache per operation, and no O(log n) structure. Memory O(C): lazy
queues that grow with N are not allowed.

## Output

    lru hits=<hits> misses=<misses> evictions=<evictions> size=<entries at the end> sum=<sum> hash=<hash> order=<order>

Bounds: `sum < N * 10^6`.

## Checks

N = 10:

    lru hits=0 misses=8 evictions=0 size=2 sum=0 hash=0 order=214464047

Small N = 50000:

    lru hits=19648 misses=10446 evictions=2756 size=4096 sum=9788912751 hash=686704027 order=604419944

Full N = 16000000.
