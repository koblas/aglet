# Spiral order

Write `spiral`, which reads the cells of a grid in clockwise spiral order.

- A grid is a list of rows, each row a list of integers, top row first, each row left to right.
- The spiral starts at the top-left cell and goes right along the top row, down the right
  column, left along the bottom row and up the left column, then repeats on the grid left
  inside, until every cell has been read exactly once. A part of a lap that has no cells left is
  skipped, so a single row is read left to right and a single column top to bottom.
- A grid is rectangular when every row has the same length as the first. A grid that is not
  rectangular gives absence.
- A grid with no rows, or whose rows are all empty, is rectangular and gives an empty list.

Examples:

- `spiral([[1, 2, 3], [4, 5, 6], [7, 8, 9]])` gives `[1, 2, 3, 6, 9, 8, 7, 4, 5]`.
- `spiral([[1, 2], [3]])` is absent.

## AGL

```agl
fn spiral(grid: List<List<Int>>) -> Option<List<Int>>
```

## Go

```go
// Spiral returns ok false when grid is not rectangular.
func Spiral(grid [][]int) (cells []int, ok bool)
```
