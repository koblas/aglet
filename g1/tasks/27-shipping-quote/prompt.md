# Shipping quote

Price a parcel. Weights are whole kilograms, distances whole kilometres, and every amount of
money is a whole number of cents. A parcel goes by the standard service or by express, and may be
marked fragile.

- `base_cost(express, weight, distance)` is the cost of carrying the parcel. By the standard
  service it is 300, plus 40 for each kilogram, plus 2 for each kilometre. By express it is twice
  the standard cost, plus 500.
- `surcharge(fragile, weight, declared_value)` is what is added for the parcel itself. Insurance
  is 1 cent for each full 100 cents of `declared_value`, which is never negative. A fragile parcel
  pays the insurance, plus 250, plus 10 for each kilogram; any other parcel pays the insurance
  only.
- `quote(express, fragile, weight, distance, declared_value)` is the base cost plus the surcharge.
  Errors, checked in this order: `weight` is less than 1 (`InvalidWeight(weight)`); `distance` is
  less than 1 (`InvalidDistance(distance)`); the parcel is over the service's weight limit, 20
  kilograms for express and 50 for standard (`TooHeavy(weight, limit)`, with `limit` the limit of
  the service asked for).
- `best_service(fragile, weight, distance, declared_value, budget)` names the service to use:
  `"express"` when the express quote succeeds and is at most `budget`; otherwise `"standard"` when
  the standard quote is at most `budget`; otherwise `"none"`. When the standard quote fails, its
  error is returned. A failed express quote is not an error by itself: the standard service is
  tried.

Example: a 5 kg parcel going 100 km costs 700 by the standard service and 1900 by express. Fragile
and declared at 2599, its surcharge is 25 + 250 + 50 = 325.

## AGL

```agl
type QuoteError =
  | InvalidWeight(weight: Int)
  | InvalidDistance(distance: Int)
  | TooHeavy(weight: Int, limit: Int)

fn base_cost(; express: Bool, weight: Int, distance: Int) -> Int

fn surcharge(; fragile: Bool, weight: Int, declared_value: Int) -> Int

fn quote(; express: Bool, fragile: Bool, weight: Int, distance: Int, declared_value: Int)
  -> Result<Int, QuoteError>

fn best_service(; fragile: Bool, weight: Int, distance: Int, declared_value: Int, budget: Int)
  -> Result<String, QuoteError>
```

## Go

```go
// QuoteError is one of the three variants below, always as a value, never a pointer.
type QuoteError interface {
	error
	isQuoteError()
}

type InvalidWeight struct{ Weight int }

type InvalidDistance struct{ Distance int }

type TooHeavy struct {
	Weight int
	Limit  int
}

func (InvalidWeight) isQuoteError()
func (InvalidDistance) isQuoteError()
func (TooHeavy) isQuoteError()
func (e InvalidWeight) Error() string
func (e InvalidDistance) Error() string
func (e TooHeavy) Error() string

func BaseCost(express bool, weight int, distance int) int

func Surcharge(fragile bool, weight int, declaredValue int) int

func Quote(express bool, fragile bool, weight int, distance int, declaredValue int) (int, error)

func BestService(fragile bool, weight int, distance int, declaredValue int, budget int) (string, error)
```
