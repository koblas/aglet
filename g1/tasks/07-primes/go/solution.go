package g1task

func PrimesBelow(n int) []int {
	crossed := make([]bool, n)
	primes := []int{}
	for p := 2; p < n; p++ {
		if crossed[p] {
			continue
		}
		primes = append(primes, p)
		for m := p * p; m < n; m += p {
			crossed[m] = true
		}
	}
	return primes
}

func PrimeFactors(n int) []int {
	factors := []int{}
	for d := 2; d*d <= n; d++ {
		for n%d == 0 {
			factors = append(factors, d)
			n /= d
		}
	}
	if n > 1 {
		factors = append(factors, n)
	}
	return factors
}
