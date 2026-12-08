package g1task

import "strings"

var symbols = []struct {
	value  int
	symbol string
}{
	{1000, "M"}, {900, "CM"}, {500, "D"}, {400, "CD"},
	{100, "C"}, {90, "XC"}, {50, "L"}, {40, "XL"},
	{10, "X"}, {9, "IX"}, {5, "V"}, {4, "IV"}, {1, "I"},
}

func ToRoman(n int) (numeral string, ok bool) {
	if n < 1 || n > 3999 {
		return "", false
	}
	var b strings.Builder
	for _, s := range symbols {
		for n >= s.value {
			b.WriteString(s.symbol)
			n -= s.value
		}
	}
	return b.String(), true
}

var symbolValue = map[byte]int{'I': 1, 'V': 5, 'X': 10, 'L': 50, 'C': 100, 'D': 500, 'M': 1000}

func FromRoman(text string) (value int, ok bool) {
	values := make([]int, len(text))
	for i := 0; i < len(text); i++ {
		v, found := symbolValue[text[i]]
		if !found {
			return 0, false
		}
		values[i] = v
	}
	total := 0
	for i, v := range values {
		if i+1 < len(values) && v < values[i+1] {
			total -= v
		} else {
			total += v
		}
	}
	back, ok := ToRoman(total)
	if !ok || back != text {
		return 0, false
	}
	return total, true
}
