# Parallel map

Write `parallel_map`, which applies a function to every item of a list in concurrent tasks and
returns the results in input order.

- Call `f` once for each item, in tasks, with at most `workers` calls running at once
  (`workers` is at least 1; it may be larger than the number of items).
- `f` returns a value or an error message. When every call succeeds, return the values in the
  order of the items they came from, whatever order the tasks finish in.
- When any call fails, return the error of the failing item that comes first in the input, even
  if a later item failed first.
- An empty list gives an empty result.

`f` is pure: it depends only on its argument. Tests check results, never the order in which
tasks ran.

Example: with `f` doubling a number and failing on a negative one with the message
`negative <n>`, `[1, 2, 3]` gives `[2, 4, 6]` and `[1, -2, 3, -4]` gives the error
`negative -2`.

## AGL

```agl
fn parallel_map(io: Io, items: List<Int>, f: fn(Int) -> Result<Int, String>; workers: Positive) -> Result<List<Int>, String>
```

## Go

An empty result may be nil or empty.

```go
func ParallelMap(items []int, workers int, f func(int) (int, error)) ([]int, error)
```
