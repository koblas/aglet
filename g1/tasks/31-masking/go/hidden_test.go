package g1task

import "testing"

func hiddenSplice(t *testing.T, text string, from, to int, insert string, want string) {
	t.Helper()
	if got := Splice(text, from, to, insert); got != want {
		t.Errorf("Splice(%q, %d, %d, %q) = %q, want %q", text, from, to, insert, got, want)
	}
}

func hiddenMask(t *testing.T, text string, keepStart, keepEnd int, symbol string, want string) {
	t.Helper()
	if got := Mask(text, keepStart, keepEnd, symbol); got != want {
		t.Errorf("Mask(%q, %d, %d, %q) = %q, want %q", text, keepStart, keepEnd, symbol, got, want)
	}
}

func hiddenBetween(t *testing.T, text, open, close, symbol string, want string) {
	t.Helper()
	if got := MaskBetween(text, open, close, symbol); got != want {
		t.Errorf("MaskBetween(%q, %q, %q, %q) = %q, want %q", text, open, close, symbol, got, want)
	}
}

func hiddenEmail(t *testing.T, address string, keep int, symbol string, want string) {
	t.Helper()
	if got := MaskEmail(address, keep, symbol); got != want {
		t.Errorf("MaskEmail(%q, %d, %q) = %q, want %q", address, keep, symbol, got, want)
	}
}

func hiddenFields(t *testing.T, line, separator string, fields []int, symbol string, want string) {
	t.Helper()
	if got := MaskFields(line, separator, fields, symbol); got != want {
		t.Errorf("MaskFields(%q, %q, %v, %q) = %q, want %q", line, separator, fields, symbol, got, want)
	}
}

func TestSplice(t *testing.T) {
	hiddenSplice(t, "hello world", 0, 5, "HOWDY", "HOWDY world")
	hiddenSplice(t, "hello world", 6, 11, "you", "hello you")
	hiddenSplice(t, "hello world", 5, 6, "", "helloworld")
	hiddenSplice(t, "abcdef", 2, 4, "-", "ab-ef")
	hiddenSplice(t, "abcdef", 4, 2, "-", "abcd-ef")
	hiddenSplice(t, "abcdef", 3, 3, "XYZ", "abcXYZdef")
}

func TestSpliceClampsPositions(t *testing.T) {
	hiddenSplice(t, "abc", -5, 1, "X", "Xbc")
	hiddenSplice(t, "abc", 2, 99, "X", "abX")
	hiddenSplice(t, "abc", 7, 9, "X", "abcX")
	hiddenSplice(t, "abc", -4, -2, "X", "Xabc")
	hiddenSplice(t, "", 0, 0, "X", "X")
}

func TestMask(t *testing.T) {
	hiddenMask(t, "4111222233334444", 0, 4, "*", "************4444")
	hiddenMask(t, "4111222233334444", 4, 0, "*", "4111************")
	hiddenMask(t, "secret", 1, 2, "#", "s###et")
	hiddenMask(t, "secret", 2, 1, "#", "se###t")
	hiddenMask(t, "secret", 0, 0, "x", "xxxxxx")
}

func TestMaskWithNothingToHide(t *testing.T) {
	hiddenMask(t, "secret", 3, 3, "*", "secret")
	hiddenMask(t, "secret", 9, 0, "*", "secret")
	hiddenMask(t, "secret", 0, 7, "*", "secret")
	hiddenMask(t, "secret", -1, 5, "*", "*ecret")
	hiddenMask(t, "secret", 5, -3, "*", "secre*")
	hiddenMask(t, "", 0, 0, "*", "")
}

func TestMaskBetween(t *testing.T) {
	hiddenBetween(t, "token=[abc123] ok", "[", "]", "*", "token=[******] ok")
	hiddenBetween(t, "pw: <<hunter2>> done", "<<", ">>", "#", "pw: <<#######>> done")
	hiddenBetween(t, "a|b|c|d", "|", "|", "_", "a|_|c|d")
	hiddenBetween(t, "say (hi) and (bye)", "(", ")", ".", "say (..) and (bye)")
	hiddenBetween(t, "x ) y ( z ) w", "(", ")", "-", "x ) y (---) w")
	hiddenBetween(t, "empty [] here", "[", "]", "*", "empty [] here")
}

func TestMaskBetweenWithoutBothMarks(t *testing.T) {
	hiddenBetween(t, "no marks", "[", "]", "*", "no marks")
	hiddenBetween(t, "only [open", "[", "]", "*", "only [open")
	hiddenBetween(t, "close] then [", "[", "]", "*", "close] then [")
	hiddenBetween(t, "one | only", "|", "|", "*", "one | only")
}

func TestMaskEmail(t *testing.T) {
	hiddenEmail(t, "alice@example.com", 1, "*", "a****@example.com")
	hiddenEmail(t, "alice@example.com", 3, ".", "ali..@example.com")
	hiddenEmail(t, "bo@example.com", 0, "*", "**@example.com")
	hiddenEmail(t, "bo@example.com", 5, "*", "bo@example.com")
	hiddenEmail(t, "a@b@c", 0, "#", "#@b@c")
	hiddenEmail(t, "not an address", 2, "*", "not an address")
}

func TestMaskFields(t *testing.T) {
	hiddenFields(t, "ann,555-0101,ann@x.org,NY", ",", []int{1, 2}, "*", "ann,********,*********,NY")
	hiddenFields(t, "ann,555-0101,ann@x.org,NY", ",", []int{0}, "#", "###,555-0101,ann@x.org,NY")
	hiddenFields(t, "a; bb; ccc", "; ", []int{2, 0}, "x", "x; bb; xxx")
	hiddenFields(t, "a,,c", ",", []int{1, 2, 7}, "*", "a,,*")
	hiddenFields(t, "single", ",", []int{0}, "*", "******")
	hiddenFields(t, "a,b", ",", nil, "*", "a,b")
}
