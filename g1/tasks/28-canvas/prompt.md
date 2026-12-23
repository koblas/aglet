# Canvas

Draw on a grid of characters. A canvas is `width` cells wide and `height` cells high, and every
cell holds a one-character string. The cell `(x, y)` is in column `x`, counted from 0 at the
left, and row `y`, counted from 0 at the top. Drawing is clipped: a cell outside the canvas is
skipped silently, and the rest of the shape is still drawn.

- `new_canvas(width, height, fill)` gives a canvas with every cell holding `fill`. Neither
  `width` nor `height` is negative.
- `set(x, y, ch)` puts `ch` in the cell `(x, y)`.
- `hline(x, y, length, ch)` puts `ch` in `length` cells of row `y`, from `(x, y)` rightwards.
- `vline(x, y, length, ch)` puts `ch` in `length` cells of column `x`, from `(x, y)` downwards.
- `rect(x, y, width, height, filled, ch)` draws the rectangle `width` cells wide and `height`
  cells high whose top-left cell is `(x, y)`: every one of its cells when `filled` is true, only
  the cells on its four edges otherwise.
- `render()` gives the rows from top to bottom, each as one string of its cells from left to
  right.

A length, width or height of zero or less draws nothing.

Example: on a 7 by 5 canvas of `"."`, `rect(1, 1, 5, 3, false, "#")` renders as

```text
.......
.#####.
.#...#.
.#####.
.......
```

## AGL

`rows` holds the rows from top to bottom, each a list of its cells from left to right.

```agl
type Canvas = { width: Int, height: Int, rows: List<List<String>> }

fn new_canvas(width: Int; height: Int, fill: String) -> Canvas

fn Canvas.set(mut self, x: Int; y: Int, ch: String)

fn Canvas.hline(mut self, x: Int; y: Int, length: Int, ch: String)

fn Canvas.vline(mut self, x: Int; y: Int, length: Int, ch: String)

fn Canvas.rect(mut self, x: Int; y: Int, width: Int, height: Int, filled: Bool, ch: String)

fn Canvas.render(self) -> List<String>
```

## Go

`Rows` holds the cells: `Rows[y][x]` is the cell `(x, y)`. An empty result may be nil or empty.

```go
type Canvas struct {
	Width  int
	Height int
	Rows   [][]string
}

func NewCanvas(width int, height int, fill string) Canvas

func (c *Canvas) Set(x int, y int, ch string)

func (c *Canvas) HLine(x int, y int, length int, ch string)

func (c *Canvas) VLine(x int, y int, length int, ch string)

func (c *Canvas) Rect(x int, y int, width int, height int, filled bool, ch string)

func (c Canvas) Render() []string
```
