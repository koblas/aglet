package g1task

import (
	"reflect"
	"testing"
)

func hiddenCheck(t *testing.T, text string, n int, want []WordCount) {
	t.Helper()
	got := TopWords(text, n)
	if len(got) == 0 && len(want) == 0 {
		return
	}
	if !reflect.DeepEqual(got, want) {
		t.Errorf("TopWords(%q, %d) = %v, want %v", text, n, got, want)
	}
}

func TestCountsAndOrders(t *testing.T) {
	hiddenCheck(t, "the cat and the hat", 2, []WordCount{{"the", 2}, {"and", 1}})
}

func TestCaseAndPunctuation(t *testing.T) {
	hiddenCheck(t, "Go, go GO!", 5, []WordCount{{"go", 3}})
}

func TestTiesAreAlphabetical(t *testing.T) {
	hiddenCheck(t, "b a c b a c d", 3, []WordCount{{"a", 2}, {"b", 2}, {"c", 2}})
}

func TestDigitsAndUnderscoresSeparate(t *testing.T) {
	hiddenCheck(t, "x1x_y y-y", 10, []WordCount{{"y", 3}, {"x", 2}})
}

func TestZeroAndEmpty(t *testing.T) {
	hiddenCheck(t, "a b c", 0, nil)
	hiddenCheck(t, "", 3, nil)
	hiddenCheck(t, " ,.!? ", 3, nil)
}

func TestFewerWordsThanAsked(t *testing.T) {
	hiddenCheck(t, "one two two", 10, []WordCount{{"two", 2}, {"one", 1}})
}

func TestLongText(t *testing.T) {
	text := "It was the best of times, it was the worst of times; it was the age of wisdom."
	hiddenCheck(t, text, 4, []WordCount{{"it", 3}, {"of", 3}, {"the", 3}, {"was", 3}})
}
