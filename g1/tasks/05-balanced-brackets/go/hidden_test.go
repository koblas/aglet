package g1task

import (
	"strings"
	"testing"
)

func hiddenCheck(t *testing.T, text string, want int, wantOK bool) {
	t.Helper()
	got, ok := FirstError(text)
	if ok != wantOK || (ok && got != want) {
		t.Errorf("FirstError(%q) = %d, %v, want %d, %v", text, got, ok, want, wantOK)
	}
}

func TestBalancedTexts(t *testing.T) {
	hiddenCheck(t, "", 0, false)
	hiddenCheck(t, "abc", 0, false)
	hiddenCheck(t, "()[]{}", 0, false)
	hiddenCheck(t, "a(b[c]d)e", 0, false)
	hiddenCheck(t, "{[()()]}", 0, false)
}

func TestCloserOfAnotherPair(t *testing.T) {
	hiddenCheck(t, "(]", 1, true)
	hiddenCheck(t, "([)]", 2, true)
	hiddenCheck(t, "{(})", 2, true)
}

func TestCloserWithNothingOpen(t *testing.T) {
	hiddenCheck(t, ")", 0, true)
	hiddenCheck(t, "ab)", 2, true)
	hiddenCheck(t, "()}", 2, true)
	hiddenCheck(t, "]((", 0, true)
}

func TestUnclosedGivesEarliestOpen(t *testing.T) {
	hiddenCheck(t, "(", 0, true)
	hiddenCheck(t, "x(()", 1, true)
	hiddenCheck(t, "a(b[c", 1, true)
	hiddenCheck(t, "{}((", 2, true)
}

func TestFirstFailureWins(t *testing.T) {
	hiddenCheck(t, "(]]", 1, true)
	hiddenCheck(t, "(()]", 3, true)
}

func TestOtherCharactersIgnored(t *testing.T) {
	hiddenCheck(t, "<(>)", 0, false)
	hiddenCheck(t, "<<", 0, false)
	hiddenCheck(t, "f(x) = [1, 2] / {y}", 0, false)
}

func TestDeepNesting(t *testing.T) {
	deep := strings.Repeat("(", 50) + strings.Repeat(")", 50)
	hiddenCheck(t, deep, 0, false)
	hiddenCheck(t, deep+"(", 100, true)
}

func TestIsBalanced(t *testing.T) {
	for _, c := range []struct {
		text string
		want bool
	}{
		{"{[()()]}", true},
		{"no brackets", true},
		{"(", false},
		{")(", false},
		{"{(})", false},
	} {
		if got := IsBalanced(c.text); got != c.want {
			t.Errorf("IsBalanced(%q) = %v, want %v", c.text, got, c.want)
		}
	}
}
