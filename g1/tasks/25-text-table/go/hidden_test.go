package g1task

import (
	"reflect"
	"testing"
)

func hiddenPad(t *testing.T, text string, width int, fill string, rightAlign bool, want string) {
	t.Helper()
	if got := Pad(text, width, fill, rightAlign); got != want {
		t.Errorf("Pad(%q, %d, %q, %v) = %q, want %q", text, width, fill, rightAlign, got, want)
	}
}

func hiddenRow(t *testing.T, cells []string, widths []int, separator string, rightAlign bool, want string) {
	t.Helper()
	if got := Row(cells, widths, separator, rightAlign); got != want {
		t.Errorf("Row(%q, %v, %q, %v) = %q, want %q", cells, widths, separator, rightAlign, got, want)
	}
}

func hiddenTable(t *testing.T, header []string, rows [][]string, separator, rule string, rightAlign bool, want []string) {
	t.Helper()
	got := Table(header, rows, separator, rule, rightAlign)
	if !reflect.DeepEqual(got, want) {
		t.Errorf("Table(%q, %q, %q, %q, %v) = %q, want %q", header, rows, separator, rule, rightAlign, got, want)
	}
}

func TestPadLeftAligned(t *testing.T) {
	hiddenPad(t, "ab", 5, " ", false, "ab   ")
	hiddenPad(t, "ab", 5, ".", false, "ab...")
	hiddenPad(t, "", 3, "-", false, "---")
}

func TestPadRightAligned(t *testing.T) {
	hiddenPad(t, "ab", 5, " ", true, "   ab")
	hiddenPad(t, "7", 3, "0", true, "007")
}

func TestPadLeavesWideText(t *testing.T) {
	hiddenPad(t, "abcdef", 4, " ", true, "abcdef")
	hiddenPad(t, "abcd", 4, "*", false, "abcd")
	hiddenPad(t, "x", 0, "*", false, "x")
	hiddenPad(t, "x", -2, "*", true, "x")
}

func TestRow(t *testing.T) {
	hiddenRow(t, []string{"a", "bb", "ccc"}, []int{3, 3, 3}, " | ", false, "a   | bb  | ccc")
	hiddenRow(t, []string{"a", "bb", "ccc"}, []int{3, 3, 3}, " | ", true, "  a |  bb | ccc")
	hiddenRow(t, []string{"id", "name"}, []int{4, 1}, ",", false, "id  ,name")
	hiddenRow(t, []string{"only"}, []int{6}, " | ", true, "  only")
	hiddenRow(t, nil, nil, " | ", true, "")
}

func TestTableLeftAligned(t *testing.T) {
	rows := [][]string{{"apple", "3"}, {"fig", "12"}, {"kiwi", "7"}}
	hiddenTable(t, []string{"item", "qty"}, rows, " | ", "-", false,
		[]string{"item  | qty", "----- | ---", "apple | 3  ", "fig   | 12 ", "kiwi  | 7  "})
}

func TestTableRightAligned(t *testing.T) {
	rows := [][]string{{"apple", "3"}, {"fig", "12"}, {"kiwi", "7"}}
	hiddenTable(t, []string{"item", "qty"}, rows, " | ", "-", true,
		[]string{"item  | qty", "----- | ---", "apple |   3", "  fig |  12", " kiwi |   7"})
}

func TestTableOtherSeparators(t *testing.T) {
	hiddenTable(t, []string{"n", "square"}, [][]string{{"2", "4"}, {"10", "100"}}, "  ", "=", true,
		[]string{"n   square", "==  ======", " 2       4", "10     100"})
	hiddenTable(t, []string{"a", "b", "c"}, [][]string{{"1", "22", "333"}}, "+", "~", false,
		[]string{"a+b +c  ", "~+~~+~~~", "1+22+333"})
}

func TestTableWithoutRows(t *testing.T) {
	hiddenTable(t, []string{"key", "value"}, nil, " ", "-", true,
		[]string{"key value", "--- -----"})
}
