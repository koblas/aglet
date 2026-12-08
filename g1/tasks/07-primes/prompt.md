# Primes

Write `primes_below`, which lists the primes less than a bound, and `prime_factors`, which
splits a number into primes.

- A prime is an integer greater than 1 whose only positive divisors are 1 and itself.
- `primes_below(n)` gives every prime `p` with `p < n`, ascending. `n` is never negative; for
  `n` of 0, 1 or 2 the list is empty. Tests use `n` up to 10 000.
- `prime_factors(n)` gives the primes whose product is `n`, each repeated as often as it divides
  `n`, ascending: `prime_factors(12)` is `[2, 2, 3]`. `n` is at least 1, and `prime_factors(1)`
  is empty. Tests use `n` up to 10^12.

Examples:

- `primes_below(20)` gives `[2, 3, 5, 7, 11, 13, 17, 19]`.
- `prime_factors(360)` gives `[2, 2, 2, 3, 3, 5]`.

## AGL

```agl
fn primes_below(n: Natural) -> List<Int>

fn prime_factors(n: Positive) -> List<Int>
```

## Go

```go
// PrimesBelow is called with n >= 0.
func PrimesBelow(n int) []int

// PrimeFactors is called with n >= 1.
func PrimeFactors(n int) []int
```
