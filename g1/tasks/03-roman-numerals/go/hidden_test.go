package g1task

import "testing"

func hiddenCheckTo(t *testing.T, n int, want string, wantOK bool) {
	t.Helper()
	got, ok := ToRoman(n)
	if ok != wantOK || (ok && got != want) {
		t.Errorf("ToRoman(%d) = %q, %v, want %q, %v", n, got, ok, want, wantOK)
	}
}

func hiddenCheckFrom(t *testing.T, text string, want int, wantOK bool) {
	t.Helper()
	got, ok := FromRoman(text)
	if ok != wantOK || (ok && got != want) {
		t.Errorf("FromRoman(%q) = %d, %v, want %d, %v", text, got, ok, want, wantOK)
	}
}

func TestToRomanSmall(t *testing.T) {
	hiddenCheckTo(t, 1, "I", true)
	hiddenCheckTo(t, 4, "IV", true)
	hiddenCheckTo(t, 9, "IX", true)
	hiddenCheckTo(t, 14, "XIV", true)
	hiddenCheckTo(t, 40, "XL", true)
	hiddenCheckTo(t, 90, "XC", true)
	hiddenCheckTo(t, 400, "CD", true)
}

func TestToRomanLarge(t *testing.T) {
	hiddenCheckTo(t, 1994, "MCMXCIV", true)
	hiddenCheckTo(t, 2024, "MMXXIV", true)
	hiddenCheckTo(t, 3888, "MMMDCCCLXXXVIII", true)
	hiddenCheckTo(t, 3999, "MMMCMXCIX", true)
}

func TestToRomanOutOfRange(t *testing.T) {
	hiddenCheckTo(t, 0, "", false)
	hiddenCheckTo(t, 4000, "", false)
	hiddenCheckTo(t, -1, "", false)
}

func TestFromRomanCanonical(t *testing.T) {
	hiddenCheckFrom(t, "I", 1, true)
	hiddenCheckFrom(t, "XLII", 42, true)
	hiddenCheckFrom(t, "CDXLIV", 444, true)
	hiddenCheckFrom(t, "MDCLXVI", 1666, true)
	hiddenCheckFrom(t, "MCMXCIV", 1994, true)
	hiddenCheckFrom(t, "MMMCMXCIX", 3999, true)
}

func TestFromRomanNonCanonical(t *testing.T) {
	hiddenCheckFrom(t, "IIII", 0, false)
	hiddenCheckFrom(t, "VV", 0, false)
	hiddenCheckFrom(t, "IC", 0, false)
	hiddenCheckFrom(t, "MMMM", 0, false)
	hiddenCheckFrom(t, "IIX", 0, false)
	hiddenCheckFrom(t, "XM", 0, false)
	hiddenCheckFrom(t, "VX", 0, false)
}

func TestFromRomanBadText(t *testing.T) {
	hiddenCheckFrom(t, "", 0, false)
	hiddenCheckFrom(t, "xlii", 0, false)
	hiddenCheckFrom(t, "XLIIA", 0, false)
	hiddenCheckFrom(t, " X", 0, false)
}

func TestRoundTripEveryNumber(t *testing.T) {
	for n := 1; n <= 3999; n++ {
		numeral, _ := ToRoman(n)
		got, ok := FromRoman(numeral)
		if !ok || got != n {
			t.Errorf("FromRoman(ToRoman(%d)) = %d, %v", n, got, ok)
		}
	}
}
