package wrap

import (
	"math/rand/v2"
	"slices"
	"strings"
	"testing"
)

func TestLines(t *testing.T) {
	tests := []struct {
		text string
		want []string
	}{
		{"", nil},
		{"   ", nil},
		{"  one   two  ", []string{"one two"}},
		{"12345 789 1", []string{"12345 789", "1"}},
		{"12345 7890", []string{"12345 7890"}},
		{"12345 78901", []string{"12345", "78901"}},
		{"a 12345678901234 b", []string{"a", "12345678901234", "b"}},
		{"a 12345678901234 c d", []string{"a", "12345678901234", "c d"}},
		{"aa bb cc", []string{"aa bb cc"}},
	}
	for _, tt := range tests {
		if got := Lines(tt.text, 10); !slices.Equal(got, tt.want) {
			t.Errorf("Lines(%q) = %q, want %q", tt.text, got, tt.want)
		}
	}
}

func TestNoWordIsLost(t *testing.T) {
	random := rand.New(rand.NewPCG(1, 2))
	for range 100 {
		words := make([]string, random.IntN(20))
		for i := range words {
			words[i] = []string{"x", "long-word"}[random.IntN(2)]
		}
		text := strings.Join(words, " ")
		if got := strings.Join(Lines(text, 12), " "); got != text {
			t.Errorf("%q became %q", text, got)
		}
	}
}
