package g1task

import (
	"fmt"
	"strconv"
	"strings"
)

type Unit interface{ isUnit() }

type Millimetre struct{}

type Centimetre struct{}

type Metre struct{}

type Kilometre struct{}

func (Millimetre) isUnit() {}
func (Centimetre) isUnit() {}
func (Metre) isUnit()      {}
func (Kilometre) isUnit()  {}

type Length struct {
	Amount int
	Unit   Unit
}

type ParseError interface {
	error
	isParseError()
}

type Empty struct{}

type MissingNumber struct{ Text string }

type MissingUnit struct{}

type UnknownUnit struct{ Text string }

func (Empty) isParseError()         {}
func (MissingNumber) isParseError() {}
func (MissingUnit) isParseError()   {}
func (UnknownUnit) isParseError()   {}

func (e Empty) Error() string         { return "empty" }
func (e MissingNumber) Error() string { return "missing number in " + e.Text }
func (e MissingUnit) Error() string   { return "missing unit" }
func (e UnknownUnit) Error() string   { return "unknown unit " + e.Text }

type Inexact struct{ Remainder int }

func (e Inexact) Error() string { return fmt.Sprintf("%d mm left over", e.Remainder) }

func factor(u Unit) int {
	switch u.(type) {
	case Centimetre:
		return 10
	case Metre:
		return 1000
	case Kilometre:
		return 1000000
	}
	return 1
}

func symbol(u Unit) string {
	switch u.(type) {
	case Centimetre:
		return "cm"
	case Metre:
		return "m"
	case Kilometre:
		return "km"
	}
	return "mm"
}

func ParseLength(text string) (Length, error) {
	trimmed := strings.Trim(text, " ")
	if trimmed == "" {
		return Length{}, Empty{}
	}
	digits := 0
	for digits < len(trimmed) && trimmed[digits] >= '0' && trimmed[digits] <= '9' {
		digits++
	}
	if digits == 0 {
		return Length{}, MissingNumber{trimmed}
	}
	amount, _ := strconv.Atoi(trimmed[:digits])
	rest := strings.Trim(trimmed[digits:], " ")
	if rest == "" {
		return Length{}, MissingUnit{}
	}
	for _, u := range []Unit{Millimetre{}, Centimetre{}, Metre{}, Kilometre{}} {
		if symbol(u) == rest {
			return Length{amount, u}, nil
		}
	}
	return Length{}, UnknownUnit{rest}
}

func ToMillimetres(length Length) int {
	return length.Amount * factor(length.Unit)
}

func Convert(length Length, to Unit) (Length, error) {
	mm := ToMillimetres(length)
	if r := mm % factor(to); r != 0 {
		return Length{}, Inexact{r}
	}
	return Length{mm / factor(to), to}, nil
}

func Add(a, plus Length) Length {
	unit := a.Unit
	if factor(plus.Unit) < factor(a.Unit) {
		unit = plus.Unit
	}
	return Length{(ToMillimetres(a) + ToMillimetres(plus)) / factor(unit), unit}
}

func FormatLength(length Length) string {
	return fmt.Sprintf("%d %s", length.Amount, symbol(length.Unit))
}
