package g1task

type Point struct {
	X int
	Y int
}

func Points(from int, to int, step int) []int {
	var out []int
	for x := from; x <= to; x += step {
		out = append(out, x)
	}
	return out
}

func Sample(f func(int) int, from int, to int, step int) []Point {
	var out []Point
	for _, x := range Points(from, to, step) {
		out = append(out, Point{x, f(x)})
	}
	return out
}

func CountWhere(keep func(int) bool, from int, to int, step int) int {
	count := 0
	for _, x := range Points(from, to, step) {
		if keep(x) {
			count++
		}
	}
	return count
}

func FirstWhere(keep func(int) bool, from int, to int, step int) (int, bool) {
	for _, x := range Points(from, to, step) {
		if keep(x) {
			return x, true
		}
	}
	return 0, false
}

func Highest(f func(int) int, from int, to int, step int) (Point, bool) {
	var best Point
	found := false
	for _, p := range Sample(f, from, to, step) {
		if !found || p.Y > best.Y {
			best, found = p, true
		}
	}
	return best, found
}

func ApplyTimes(f func(int) int, x int, times int) int {
	for i := 0; i < times; i++ {
		x = f(x)
	}
	return x
}
