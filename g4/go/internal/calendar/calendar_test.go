package calendar

import "testing"

func date(t *testing.T, s string) Date {
	t.Helper()
	d, ok := ParseDate(s)
	if !ok {
		t.Fatalf("bad date %q", s)
	}
	return d
}

func TestParseDate(t *testing.T) {
	for _, text := range []string{"2000-01-01", "2028-02-29", "2099-12-31"} {
		if got := date(t, text).String(); got != text {
			t.Errorf("%q prints as %q", text, got)
		}
	}
	for _, text := range []string{
		"", "2026-02-29", "2026-13-01", "2026-00-10", "2026-01-00", "1999-12-31", "2100-01-01",
		"2026-1-01", "2026-01-1", "2026/01/01", "2026-01-01 ", "02026-01-01",
	} {
		if d, ok := ParseDate(text); ok {
			t.Errorf("ParseDate(%q) = %s, want it refused", text, d)
		}
	}
}

func TestParsePeriod(t *testing.T) {
	for _, text := range []string{"2000-01", "2026-12", "2099-12"} {
		if got, ok := ParsePeriod(text); !ok || got.String() != text {
			t.Errorf("ParsePeriod(%q) = %s, %t", text, got, ok)
		}
	}
	for _, text := range []string{"", "2026", "2026-13", "2026-1", "1999-12", "2100-01", "2026-01-01"} {
		if _, ok := ParsePeriod(text); ok {
			t.Errorf("ParsePeriod(%q) is accepted", text)
		}
	}
}

func TestPeriodDays(t *testing.T) {
	for text, want := range map[string]int{"2026-01": 31, "2026-02": 28, "2028-02": 29, "2026-12": 31} {
		p, _ := ParsePeriod(text)
		if got := p.Days(); got != want {
			t.Errorf("%s has %d days, want %d", text, got, want)
		}
	}
}

func TestPeriodEnds(t *testing.T) {
	p, _ := ParsePeriod("2099-12")
	if got := (p + 1).First().String(); got != "2100-01-01" {
		t.Errorf("the month after 2099-12 starts on %s", got)
	}
	if !p.Contains(p.First()) || !p.Contains(p.Last()) || p.Contains(p.First()-1) || p.Contains(p.Last()+1) {
		t.Error("a period holds its first to its last day and no others")
	}
	if got := p.Last().Period(); got != p {
		t.Errorf("the last day of %s is in %s", p, got)
	}
}

func TestDateArithmetic(t *testing.T) {
	if got := date(t, "2028-02-28") + 2; got != date(t, "2028-03-01") {
		t.Errorf("got %s", got)
	}
	if got := date(t, "2026-05-01") - date(t, "2026-03-16"); got != 46 {
		t.Errorf("got %d days, want 46", got)
	}
}
