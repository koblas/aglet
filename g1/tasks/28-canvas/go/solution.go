package g1task

import "strings"

type Canvas struct {
	Width  int
	Height int
	Rows   [][]string
}

func NewCanvas(width int, height int, fill string) Canvas {
	rows := make([][]string, height)
	for y := range rows {
		rows[y] = make([]string, width)
		for x := range rows[y] {
			rows[y][x] = fill
		}
	}
	return Canvas{Width: width, Height: height, Rows: rows}
}

func (c *Canvas) Set(x int, y int, ch string) {
	if x < 0 || x >= c.Width || y < 0 || y >= c.Height {
		return
	}
	c.Rows[y][x] = ch
}

func (c *Canvas) HLine(x int, y int, length int, ch string) {
	for i := 0; i < length; i++ {
		c.Set(x+i, y, ch)
	}
}

func (c *Canvas) VLine(x int, y int, length int, ch string) {
	for i := 0; i < length; i++ {
		c.Set(x, y+i, ch)
	}
}

func (c *Canvas) Rect(x int, y int, width int, height int, filled bool, ch string) {
	if width <= 0 || height <= 0 {
		return
	}
	if filled {
		for i := 0; i < height; i++ {
			c.HLine(x, y+i, width, ch)
		}
		return
	}
	c.HLine(x, y, width, ch)
	c.HLine(x, y+height-1, width, ch)
	c.VLine(x, y, height, ch)
	c.VLine(x+width-1, y, height, ch)
}

func (c Canvas) Render() []string {
	out := make([]string, 0, len(c.Rows))
	for _, cells := range c.Rows {
		out = append(out, strings.Join(cells, ""))
	}
	return out
}
