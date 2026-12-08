package g1task

import (
	"fmt"
	"reflect"
	"testing"
)

func hiddenPeople(t *testing.T, lines []string, want []Person) {
	t.Helper()
	got, err := ParsePeople(lines)
	if err != nil {
		t.Errorf("ParsePeople(%q) error %v", lines, err)
		return
	}
	if len(got) == 0 && len(want) == 0 {
		return
	}
	if !reflect.DeepEqual(got, want) {
		t.Errorf("ParsePeople(%q) = %v, want %v", lines, got, want)
	}
}

func hiddenFails(t *testing.T, lines []string, want error) {
	t.Helper()
	_, err := ParsePeople(lines)
	if !reflect.DeepEqual(err, want) {
		t.Errorf("ParsePeople(%q) error = %#v, want %#v", lines, err, want)
	}
}

func hiddenRowFails(t *testing.T, age, email string, want error) {
	t.Helper()
	hiddenFails(t, []string{fmt.Sprintf("Ann,%s,%s", age, email)}, want)
}

func TestPlainRows(t *testing.T) {
	hiddenPeople(t, []string{"Ann,34,ann@example.com", "Bo,7,bo@x.org"},
		[]Person{{"Ann", 34, "ann@example.com"}, {"Bo", 7, "bo@x.org"}})
}

func TestHeaderBlankLinesAndSpaces(t *testing.T) {
	hiddenPeople(t, []string{"name, age, email", "", "  Ann Lee , 34 ,ann@example.com  ", "   "},
		[]Person{{"Ann Lee", 34, "ann@example.com"}})
}

func TestOnlyTheFirstLineIsAHeader(t *testing.T) {
	hiddenFails(t, []string{"", "name,age,email", "name,age,email"}, CsvError{3, BadAge{"age"}})
	hiddenFails(t, []string{"Name,age,email"}, CsvError{1, BadAge{"age"}})
}

func TestNoRows(t *testing.T) {
	hiddenPeople(t, nil, nil)
	hiddenPeople(t, []string{"name,age,email"}, nil)
	hiddenPeople(t, []string{"", "  "}, nil)
}

func TestWrongFieldCount(t *testing.T) {
	hiddenFails(t, []string{"Ann,34"}, CsvError{1, WrongFieldCount{2}})
	hiddenFails(t, []string{"Ann,34,a@b.c,"}, CsvError{1, WrongFieldCount{4}})
	hiddenFails(t, []string{"Ok,1,a@b.c", "", ",,,,"}, CsvError{3, WrongFieldCount{5}})
}

func TestEmptyNameIsCheckedBeforeAge(t *testing.T) {
	hiddenFails(t, []string{" ,x,y"}, CsvError{1, EmptyName{}})
}

func TestBadAge(t *testing.T) {
	hiddenRowFails(t, "-1", "a@b.c", CsvError{1, BadAge{"-1"}})
	hiddenRowFails(t, "+5", "a@b.c", CsvError{1, BadAge{"+5"}})
	hiddenRowFails(t, "151", "a@b.c", CsvError{1, BadAge{"151"}})
	hiddenRowFails(t, "0150", "a@b.c", CsvError{1, BadAge{"0150"}})
	hiddenRowFails(t, "", "a@b.c", CsvError{1, BadAge{""}})
	hiddenRowFails(t, "3.5", "bad", CsvError{1, BadAge{"3.5"}})
}

func TestAgeEdgesAccepted(t *testing.T) {
	hiddenPeople(t, []string{"A,007,a@b.c", "B,150,b@b.c", "C,0,c@b.c"},
		[]Person{{"A", 7, "a@b.c"}, {"B", 150, "b@b.c"}, {"C", 0, "c@b.c"}})
}

func TestBadEmail(t *testing.T) {
	hiddenRowFails(t, "1", "annexample.com", CsvError{1, BadEmail{"annexample.com"}})
	hiddenRowFails(t, "1", "@example.com", CsvError{1, BadEmail{"@example.com"}})
	hiddenRowFails(t, "1", "a@b@c.com", CsvError{1, BadEmail{"a@b@c.com"}})
	hiddenRowFails(t, "1", "a@.com", CsvError{1, BadEmail{"a@.com"}})
	hiddenRowFails(t, "1", "a@com", CsvError{1, BadEmail{"a@com"}})
	hiddenRowFails(t, "1", "a@com.", CsvError{1, BadEmail{"a@com."}})
	hiddenRowFails(t, "1", "a@b.c", nil)
}

func TestFirstWrongLineWins(t *testing.T) {
	hiddenFails(t, []string{"name,age,email", "Ann,1,a@b.c", "Bo,x,bad", "Cy"}, CsvError{3, BadAge{"x"}})
}
