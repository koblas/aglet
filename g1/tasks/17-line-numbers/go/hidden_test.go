package g1task

import (
	"reflect"
	"testing"
)

type hiddenFakeConsole struct {
	input   []string
	printed []string
}

func (c *hiddenFakeConsole) ReadLine() (string, bool, error) {
	if len(c.input) == 0 {
		return "", false, nil
	}
	line := c.input[0]
	c.input = c.input[1:]
	return line, true, nil
}

func (c *hiddenFakeConsole) Print(line string) error {
	c.printed = append(c.printed, line)
	return nil
}

func hiddenCheck(t *testing.T, input []string, want []string) {
	t.Helper()
	c := &hiddenFakeConsole{input: input}
	n, err := NumberLines(c)
	if err != nil {
		t.Fatalf("NumberLines(%q) failed: %v", input, err)
	}
	if n != len(want) {
		t.Errorf("NumberLines(%q) = %d, want %d", input, n, len(want))
	}
	if len(c.printed) == 0 && len(want) == 0 {
		return
	}
	if !reflect.DeepEqual(c.printed, want) {
		t.Errorf("NumberLines(%q) printed %q, want %q", input, c.printed, want)
	}
}

func TestNumbersEveryLine(t *testing.T) {
	hiddenCheck(t, []string{"one", "two", "three"}, []string{"1: one", "2: two", "3: three"})
}

func TestBlankLinesCountButAreNotPrinted(t *testing.T) {
	hiddenCheck(t, []string{"alpha", "", "  ", "beta"}, []string{"1: alpha", "4: beta"})
}

func TestSpacesAreKept(t *testing.T) {
	hiddenCheck(t, []string{"", "", "  x", "y  "}, []string{"3:   x", "4: y  "})
}

func TestNoInput(t *testing.T) {
	hiddenCheck(t, nil, nil)
}

func TestOnlyBlankLines(t *testing.T) {
	hiddenCheck(t, []string{"", " ", "   "}, nil)
}

func TestTwoDigitNumbers(t *testing.T) {
	input := []string{"a", "b", "", "d", "e", "", "g", "h", "", "j", "k", "", "m"}
	want := []string{"1: a", "2: b", "4: d", "5: e", "7: g", "8: h", "10: j", "11: k", "13: m"}
	hiddenCheck(t, input, want)
}
