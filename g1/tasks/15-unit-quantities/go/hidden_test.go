package g1task

import (
	"reflect"
	"testing"
)

func hiddenParsed(t *testing.T, text string, want Length) {
	t.Helper()
	got, err := ParseLength(text)
	if err != nil || got != want {
		t.Errorf("ParseLength(%q) = %#v, %v; want %#v", text, got, err, want)
	}
}

func hiddenParseFails(t *testing.T, text string, want error) {
	t.Helper()
	_, err := ParseLength(text)
	if !reflect.DeepEqual(err, want) {
		t.Errorf("ParseLength(%q) error = %#v, want %#v", text, err, want)
	}
}

func hiddenMm(t *testing.T, length Length, want int) {
	t.Helper()
	if got := ToMillimetres(length); got != want {
		t.Errorf("ToMillimetres(%#v) = %v, want %v", length, got, want)
	}
}

func hiddenConverted(t *testing.T, length Length, to Unit, want Length) {
	t.Helper()
	got, err := Convert(length, to)
	if err != nil || got != want {
		t.Errorf("Convert(%#v, %#v) = %#v, %v; want %#v", length, to, got, err, want)
	}
}

func hiddenConvertFails(t *testing.T, length Length, to Unit, want error) {
	t.Helper()
	_, err := Convert(length, to)
	if !reflect.DeepEqual(err, want) {
		t.Errorf("Convert(%#v, %#v) error = %#v, want %#v", length, to, err, want)
	}
}

func hiddenAdd(t *testing.T, a, plus, want Length) {
	t.Helper()
	if got := Add(a, plus); got != want {
		t.Errorf("Add(%#v, %#v) = %#v, want %#v", a, plus, got, want)
	}
}

func hiddenFormat(t *testing.T, length Length, want string) {
	t.Helper()
	if got := FormatLength(length); got != want {
		t.Errorf("FormatLength(%#v) = %q, want %q", length, got, want)
	}
}

func TestParseLengths(t *testing.T) {
	hiddenParsed(t, "12km", Length{12, Kilometre{}})
	hiddenParsed(t, "300 m", Length{300, Metre{}})
	hiddenParsed(t, " 5cm ", Length{5, Centimetre{}})
	hiddenParsed(t, "007mm", Length{7, Millimetre{}})
	hiddenParsed(t, "0 m", Length{0, Metre{}})
	hiddenParsed(t, "1   km", Length{1, Kilometre{}})
}

func TestParseEmpty(t *testing.T) {
	hiddenParseFails(t, "", Empty{})
	hiddenParseFails(t, "   ", Empty{})
}

func TestParseMissingNumber(t *testing.T) {
	hiddenParseFails(t, "km", MissingNumber{"km"})
	hiddenParseFails(t, " -5m", MissingNumber{"-5m"})
	hiddenParseFails(t, "+5 m", MissingNumber{"+5 m"})
}

func TestParseMissingUnit(t *testing.T) {
	hiddenParseFails(t, "12", MissingUnit{})
	hiddenParseFails(t, " 12   ", MissingUnit{})
}

func TestParseUnknownUnit(t *testing.T) {
	hiddenParseFails(t, "1.5km", UnknownUnit{".5km"})
	hiddenParseFails(t, "12 k m", UnknownUnit{"k m"})
	hiddenParseFails(t, "3 KM", UnknownUnit{"KM"})
	hiddenParseFails(t, "4 mm2", UnknownUnit{"mm2"})
	hiddenParseFails(t, "5 metres", UnknownUnit{"metres"})
}

func TestToMillimetres(t *testing.T) {
	hiddenMm(t, Length{12, Kilometre{}}, 12000000)
	hiddenMm(t, Length{5, Centimetre{}}, 50)
	hiddenMm(t, Length{3, Millimetre{}}, 3)
	hiddenMm(t, Length{0, Metre{}}, 0)
}

func TestConvertExact(t *testing.T) {
	hiddenConverted(t, Length{3, Kilometre{}}, Metre{}, Length{3000, Metre{}})
	hiddenConverted(t, Length{2, Metre{}}, Centimetre{}, Length{200, Centimetre{}})
	hiddenConverted(t, Length{5, Centimetre{}}, Millimetre{}, Length{50, Millimetre{}})
	hiddenConverted(t, Length{7, Kilometre{}}, Kilometre{}, Length{7, Kilometre{}})
	hiddenConverted(t, Length{3000, Metre{}}, Kilometre{}, Length{3, Kilometre{}})
}

func TestConvertInexact(t *testing.T) {
	hiddenConvertFails(t, Length{1234, Millimetre{}}, Metre{}, Inexact{234})
	hiddenConvertFails(t, Length{1250, Metre{}}, Kilometre{}, Inexact{250000})
	hiddenConvertFails(t, Length{15, Millimetre{}}, Centimetre{}, Inexact{5})
	hiddenConvertFails(t, Length{120, Centimetre{}}, Metre{}, Inexact{200})
}

func TestAddUsesTheSmallerUnit(t *testing.T) {
	hiddenAdd(t, Length{1, Kilometre{}}, Length{250, Metre{}}, Length{1250, Metre{}})
	hiddenAdd(t, Length{5, Centimetre{}}, Length{3, Millimetre{}}, Length{53, Millimetre{}})
	hiddenAdd(t, Length{2, Metre{}}, Length{2, Metre{}}, Length{4, Metre{}})
	hiddenAdd(t, Length{0, Kilometre{}}, Length{7, Centimetre{}}, Length{7, Centimetre{}})
}

func TestFormatLength(t *testing.T) {
	hiddenFormat(t, Length{12, Kilometre{}}, "12 km")
	hiddenFormat(t, Length{0, Millimetre{}}, "0 mm")
	hiddenFormat(t, Length{300, Metre{}}, "300 m")
	hiddenFormat(t, Length{5, Centimetre{}}, "5 cm")
}
