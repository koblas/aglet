package g1task

import (
	"reflect"
	"testing"
)

func hiddenCheckPrimes(t *testing.T, n int, want []int) {
	t.Helper()
	got := PrimesBelow(n)
	if len(got) == 0 && len(want) == 0 {
		return
	}
	if !reflect.DeepEqual(got, want) {
		t.Errorf("PrimesBelow(%d) = %v, want %v", n, got, want)
	}
}

func hiddenCheckFactors(t *testing.T, n int, want []int) {
	t.Helper()
	got := PrimeFactors(n)
	if len(got) == 0 && len(want) == 0 {
		return
	}
	if !reflect.DeepEqual(got, want) {
		t.Errorf("PrimeFactors(%d) = %v, want %v", n, got, want)
	}
}

func TestPrimesBelowTwenty(t *testing.T) {
	hiddenCheckPrimes(t, 20, []int{2, 3, 5, 7, 11, 13, 17, 19})
}

func TestPrimesBelowSmallBounds(t *testing.T) {
	hiddenCheckPrimes(t, 0, nil)
	hiddenCheckPrimes(t, 1, nil)
	hiddenCheckPrimes(t, 2, nil)
	hiddenCheckPrimes(t, 3, []int{2})
	hiddenCheckPrimes(t, 4, []int{2, 3})
}

func TestPrimesBelowExcludesBound(t *testing.T) {
	hiddenCheckPrimes(t, 13, []int{2, 3, 5, 7, 11})
	hiddenCheckPrimes(t, 14, []int{2, 3, 5, 7, 11, 13})
}

func TestPrimesBelowTenThousand(t *testing.T) {
	primes := PrimesBelow(10000)
	if len(primes) != 1229 || primes[len(primes)-1] != 9973 {
		t.Errorf("PrimesBelow(10000) has %d primes, want 1229 ending in 9973", len(primes))
	}
}

func TestFactorsOfSmallNumbers(t *testing.T) {
	hiddenCheckFactors(t, 1, nil)
	hiddenCheckFactors(t, 2, []int{2})
	hiddenCheckFactors(t, 12, []int{2, 2, 3})
	hiddenCheckFactors(t, 97, []int{97})
}

func TestFactorsWithMultiplicity(t *testing.T) {
	hiddenCheckFactors(t, 360, []int{2, 2, 2, 3, 3, 5})
	hiddenCheckFactors(t, 1024, []int{2, 2, 2, 2, 2, 2, 2, 2, 2, 2})
	hiddenCheckFactors(t, 49, []int{7, 7})
	hiddenCheckFactors(t, 99460729, []int{9973, 9973})
}

func TestFactorsOfLargeNumbers(t *testing.T) {
	hiddenCheckFactors(t, 600851475143, []int{71, 839, 1471, 6857})
	hiddenCheckFactors(t, 999983, []int{999983})
	hiddenCheckFactors(t, 1999966, []int{2, 999983})
}
