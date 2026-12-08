# Merge intervals

Write `merge`, which merges overlapping intervals of integers, and `covered`, which counts the
integers a list of intervals holds.

- An interval holds every integer from `low` to `high`, both included. An interval whose `low` is
  greater than its `high` holds nothing and is dropped.
- Two intervals overlap when some integer is in both: `[1, 3]` and `[3, 5]` overlap, `[1, 2]` and
  `[3, 4]` do not.
- The result holds exactly the integers the input intervals hold, as the fewest intervals: every
  set of intervals that overlap, directly or through others, becomes one interval from the
  smallest `low` among them to the largest `high`. No two intervals of the result overlap.
- The input may be in any order and may repeat intervals. The result is sorted by `low`,
  ascending.
- `covered` gives the number of distinct integers held by at least one of the intervals: 0 for
  an empty list.
- Bounds may be negative. No test comes near the limits of a 64-bit integer.

Examples:

- `merge([[1, 3], [2, 6], [8, 10], [15, 18]])` gives `[[1, 6], [8, 10], [15, 18]]`.
- `merge([[5, 7], [1, 2], [3, 4]])` gives `[[1, 2], [3, 4], [5, 7]]`.
- `covered([[1, 3], [2, 6], [8, 10]])` gives `9`.

Here `[a, b]` is the interval with `low` `a` and `high` `b`.

## AGL

```agl
type Interval = { low: Int, high: Int }

fn merge(intervals: List<Interval>) -> List<Interval>

fn covered(intervals: List<Interval>) -> Int
```

## Go

```go
type Interval struct {
	Low  int
	High int
}

func Merge(intervals []Interval) []Interval

func Covered(intervals []Interval) int
```
