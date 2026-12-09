# Number table

Evaluate a function over evenly spaced whole numbers. The points from `from` to `to` by `step`
are `from`, `from + step`, `from + 2 * step` and so on, for as long as they are at most `to`:
`to` is included when a step lands on it, and there are no points when `from` is greater than
`to`. `step` is at least 1.

- `points(from, to, step)` lists the points, in ascending order.
- `sample(f, from, to, step)` pairs each point `x` with `f(x)`, in the order of the points.
- `count_where(keep, from, to, step)` is the number of points for which `keep` is true.
- `first_where(keep, from, to, step)` is the first point for which `keep` is true, if there is
  one.
- `highest(f, from, to, step)` is the point `x` with the greatest `f(x)`, paired with that value,
  if there are any points. When several points share the greatest value, it is the first of them.
- `apply_times(f, x, times)` applies `f` to `x`, then to the result, and so on, `times` times in
  all: with `times` 2 it is `f(f(x))`. With `times` zero or less it is `x`.

Example: with `f(x) = x * x`, `sample(f, -2, 5, 3)` is `(-2, 4)`, `(1, 1)`, `(4, 16)`, and
`first_where` for `f(x) > 50` over the points from 1 to 100 by 5 is 11.

## AGL

```agl
fn points(from: Int; to: Int, step: Positive) -> List<Int>

fn sample(f: fn(Int) -> Int; from: Int, to: Int, step: Positive) -> List<(Int, Int)>

fn count_where(keep: fn(Int) -> Bool; from: Int, to: Int, step: Positive) -> Int

fn first_where(keep: fn(Int) -> Bool; from: Int, to: Int, step: Positive) -> Option<Int>

fn highest(f: fn(Int) -> Int; from: Int, to: Int, step: Positive) -> Option<(Int, Int)>

fn apply_times(f: fn(Int) -> Int, x: Int; times: Int) -> Int
```

## Go

A point paired with a value is a `Point`. `FirstWhere` and `Highest` return false as their second
result when there is nothing to return. An empty list may be nil or empty.

```go
type Point struct {
	X int
	Y int
}

func Points(from int, to int, step int) []int

func Sample(f func(int) int, from int, to int, step int) []Point

func CountWhere(keep func(int) bool, from int, to int, step int) int

func FirstWhere(keep func(int) bool, from int, to int, step int) (int, bool)

func Highest(f func(int) int, from int, to int, step int) (Point, bool)

func ApplyTimes(f func(int) int, x int, times int) int
```
