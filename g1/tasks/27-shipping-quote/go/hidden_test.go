package g1task

import (
	"reflect"
	"testing"
)

func hiddenBase(t *testing.T, express bool, weight, distance int, want int) {
	t.Helper()
	if got := BaseCost(express, weight, distance); got != want {
		t.Errorf("BaseCost(%v, %d, %d) = %d, want %d", express, weight, distance, got, want)
	}
}

func hiddenSurcharge(t *testing.T, fragile bool, weight, declaredValue int, want int) {
	t.Helper()
	if got := Surcharge(fragile, weight, declaredValue); got != want {
		t.Errorf("Surcharge(%v, %d, %d) = %d, want %d", fragile, weight, declaredValue, got, want)
	}
}

func hiddenQuote(t *testing.T, express, fragile bool, weight, distance, declaredValue int, want int, wantErr error) {
	t.Helper()
	got, err := Quote(express, fragile, weight, distance, declaredValue)
	if !reflect.DeepEqual(err, wantErr) || (wantErr == nil && got != want) {
		t.Errorf("Quote(%v, %v, %d, %d, %d) = %d, %#v; want %d, %#v",
			express, fragile, weight, distance, declaredValue, got, err, want, wantErr)
	}
}

func hiddenBest(t *testing.T, fragile bool, weight, distance, declaredValue, budget int, want string, wantErr error) {
	t.Helper()
	got, err := BestService(fragile, weight, distance, declaredValue, budget)
	if !reflect.DeepEqual(err, wantErr) || (wantErr == nil && got != want) {
		t.Errorf("BestService(%v, %d, %d, %d, %d) = %q, %#v; want %q, %#v",
			fragile, weight, distance, declaredValue, budget, got, err, want, wantErr)
	}
}

func TestBaseCost(t *testing.T) {
	hiddenBase(t, false, 1, 1, 342)
	hiddenBase(t, false, 5, 100, 700)
	hiddenBase(t, false, 100, 5, 4310)
	hiddenBase(t, true, 5, 100, 1900)
	hiddenBase(t, true, 1, 1, 1184)
}

func TestSurcharge(t *testing.T) {
	hiddenSurcharge(t, false, 5, 0, 0)
	hiddenSurcharge(t, false, 5, 2599, 25)
	hiddenSurcharge(t, false, 2599, 5, 0)
	hiddenSurcharge(t, true, 5, 0, 300)
	hiddenSurcharge(t, true, 5, 2599, 325)
	hiddenSurcharge(t, true, 12, 100, 371)
}

func TestQuote(t *testing.T) {
	hiddenQuote(t, false, false, 5, 100, 0, 700, nil)
	hiddenQuote(t, true, false, 5, 100, 0, 1900, nil)
	hiddenQuote(t, false, true, 5, 100, 0, 1000, nil)
	hiddenQuote(t, true, true, 5, 100, 2599, 2225, nil)
	hiddenQuote(t, false, false, 10, 30, 2000, 780, nil)
	hiddenQuote(t, false, false, 30, 10, 2000, 1540, nil)
}

func TestQuoteWeightLimits(t *testing.T) {
	hiddenQuote(t, true, false, 20, 1, 0, 2704, nil)
	hiddenQuote(t, true, false, 21, 1, 0, 0, TooHeavy{21, 20})
	hiddenQuote(t, false, false, 50, 1, 0, 2302, nil)
	hiddenQuote(t, false, true, 51, 1, 0, 0, TooHeavy{51, 50})
}

func TestQuoteErrorsInOrder(t *testing.T) {
	hiddenQuote(t, false, false, 0, 0, 0, 0, InvalidWeight{0})
	hiddenQuote(t, true, false, -3, 10, 0, 0, InvalidWeight{-3})
	hiddenQuote(t, false, false, 10, 0, 0, 0, InvalidDistance{0})
	hiddenQuote(t, true, false, 99, -7, 0, 0, InvalidDistance{-7})
}

func TestBestService(t *testing.T) {
	hiddenBest(t, false, 5, 100, 0, 1900, "express", nil)
	hiddenBest(t, false, 5, 100, 0, 1899, "standard", nil)
	hiddenBest(t, false, 5, 100, 0, 700, "standard", nil)
	hiddenBest(t, false, 5, 100, 0, 699, "none", nil)
	hiddenBest(t, true, 5, 100, 2599, 2225, "express", nil)
	hiddenBest(t, true, 5, 100, 2599, 1025, "standard", nil)
}

func TestBestServiceWhenExpressIsTooHeavy(t *testing.T) {
	hiddenBest(t, false, 30, 10, 0, 100000, "standard", nil)
	hiddenBest(t, false, 30, 10, 0, 1519, "none", nil)
}

func TestBestServiceErrors(t *testing.T) {
	hiddenBest(t, false, 51, 10, 0, 100000, "", TooHeavy{51, 50})
	hiddenBest(t, true, 0, 10, 0, 100000, "", InvalidWeight{0})
	hiddenBest(t, false, 5, 0, 0, 0, "", InvalidDistance{0})
}
