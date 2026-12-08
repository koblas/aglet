package g1task

func Produce(items []int, out chan<- int) {
	for _, n := range items {
		out <- n
	}
	close(out)
}

func Transform(in <-chan int, out chan<- int, step func(int) (int, bool)) {
	for n := range in {
		if m, ok := step(n); ok {
			out <- m
		}
	}
	close(out)
}

func RunPipeline(items []int, step func(int) (int, bool)) []int {
	raw := make(chan int, 1)
	done := make(chan int, 1)
	go Produce(items, raw)
	go Transform(raw, done, step)
	var out []int
	for n := range done {
		out = append(out, n)
	}
	return out
}
