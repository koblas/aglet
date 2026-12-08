package g1task

func Spiral(grid [][]int) (cells []int, ok bool) {
	if len(grid) == 0 {
		return []int{}, true
	}
	width := len(grid[0])
	for _, row := range grid {
		if len(row) != width {
			return nil, false
		}
	}
	out := []int{}
	top, bottom, left, right := 0, len(grid)-1, 0, width-1
	for top <= bottom && left <= right {
		for c := left; c <= right; c++ {
			out = append(out, grid[top][c])
		}
		top++
		for r := top; r <= bottom; r++ {
			out = append(out, grid[r][right])
		}
		right--
		if top <= bottom {
			for c := right; c >= left; c-- {
				out = append(out, grid[bottom][c])
			}
			bottom--
		}
		if left <= right {
			for r := bottom; r >= top; r-- {
				out = append(out, grid[r][left])
			}
			left++
		}
	}
	return out, true
}
