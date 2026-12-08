package g1task

import "testing"

func hiddenCheckEncode(t *testing.T, text, want string) {
	t.Helper()
	if got := Encode(text); got != want {
		t.Errorf("Encode(%q) = %q, want %q", text, got, want)
	}
}

func hiddenCheckDecode(t *testing.T, text, want string, wantOK bool) {
	t.Helper()
	got, ok := Decode(text)
	if ok != wantOK || (ok && got != want) {
		t.Errorf("Decode(%q) = %q, %v, want %q, %v", text, got, ok, want, wantOK)
	}
}

func TestEncodeRuns(t *testing.T) {
	hiddenCheckEncode(t, "aaabcc", "3a1b2c")
	hiddenCheckEncode(t, "abab", "1a1b1a1b")
}

func TestEncodeSingleAndPunctuation(t *testing.T) {
	hiddenCheckEncode(t, "x", "1x")
	hiddenCheckEncode(t, "  !!", "2 2!")
}

func TestEncodeLongRunAndEmpty(t *testing.T) {
	hiddenCheckEncode(t, "aaaaaaaaaaaab", "12a1b")
	hiddenCheckEncode(t, "", "")
}

func TestDecodeGroups(t *testing.T) {
	hiddenCheckDecode(t, "3a1b2c", "aaabcc", true)
	hiddenCheckDecode(t, "12x1y", "xxxxxxxxxxxxy", true)
	hiddenCheckDecode(t, "2 2!", "  !!", true)
}

func TestDecodeNonMaximalAndEmpty(t *testing.T) {
	hiddenCheckDecode(t, "2a1a", "aaa", true)
	hiddenCheckDecode(t, "", "", true)
}

func TestDecodeLargeCount(t *testing.T) {
	got, ok := Decode("100z")
	if !ok || len(got) != 100 {
		t.Errorf("Decode(%q) has length %d, %v, want 100, true", "100z", len(got), ok)
	}
}

func TestDecodeMalformed(t *testing.T) {
	hiddenCheckDecode(t, "3a2", "", false)
	hiddenCheckDecode(t, "ab", "", false)
	hiddenCheckDecode(t, "03a", "", false)
	hiddenCheckDecode(t, "a3", "", false)
	hiddenCheckDecode(t, "0a", "", false)
	hiddenCheckDecode(t, "3", "", false)
}

func TestRoundTrip(t *testing.T) {
	hiddenCheckEncode(t, "mississippi", "1m1i2s1i2s1i2p1i")
	hiddenCheckDecode(t, Encode("mississippi"), "mississippi", true)
}
