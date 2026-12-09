package g1task

import "fmt"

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

func (InvalidWeight) isQuoteError()   {}
func (InvalidDistance) isQuoteError() {}
func (TooHeavy) isQuoteError()        {}

func (e InvalidWeight) Error() string   { return fmt.Sprintf("invalid weight %d", e.Weight) }
func (e InvalidDistance) Error() string { return fmt.Sprintf("invalid distance %d", e.Distance) }
func (e TooHeavy) Error() string        { return fmt.Sprintf("%d kg is over %d kg", e.Weight, e.Limit) }

func BaseCost(express bool, weight int, distance int) int {
	standard := 300 + 40*weight + 2*distance
	if express {
		return 2*standard + 500
	}
	return standard
}

func Surcharge(fragile bool, weight int, declaredValue int) int {
	insurance := declaredValue / 100
	if fragile {
		return insurance + 250 + 10*weight
	}
	return insurance
}

func Quote(express bool, fragile bool, weight int, distance int, declaredValue int) (int, error) {
	if weight < 1 {
		return 0, InvalidWeight{weight}
	}
	if distance < 1 {
		return 0, InvalidDistance{distance}
	}
	limit := 50
	if express {
		limit = 20
	}
	if weight > limit {
		return 0, TooHeavy{weight, limit}
	}
	return BaseCost(express, weight, distance) + Surcharge(fragile, weight, declaredValue), nil
}

func BestService(fragile bool, weight int, distance int, declaredValue int, budget int) (string, error) {
	if cost, err := Quote(true, fragile, weight, distance, declaredValue); err == nil && cost <= budget {
		return "express", nil
	}
	cost, err := Quote(false, fragile, weight, distance, declaredValue)
	if err != nil {
		return "", err
	}
	if cost <= budget {
		return "standard", nil
	}
	return "none", nil
}
