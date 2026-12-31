package wrap

import (
	"slices"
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
	}
	for _, tt := range tests {
		if got := Lines(tt.text, 10); !slices.Equal(got, tt.want) {
			t.Errorf("Lines(%q) = %q, want %q", tt.text, got, tt.want)
		}
	}
}
