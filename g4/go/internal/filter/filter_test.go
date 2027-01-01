package filter

import (
	"reflect"
	"strings"
	"testing"
)

func TestParse(t *testing.T) {
	a := TextTest{Field: Account, Operator: Equal, Value: "a"}
	b := TextTest{Field: Name, Operator: Contains, Value: `b "c"`}
	c := CountTest{Operator: GreaterOrEqual, Value: 3}
	tests := []struct {
		text string
		want Expr
	}{
		{"account=a", a},
		{`account="a"`, a},
		{`account=a or name~"b \"c\"" and lines>=3`, Or{a, And{b, c}}},
		{`(account=a or name~"b \"c\"")and lines>=3`, And{Or{a, b}, c}},
		{"account=a or account=a or lines >= 3", Or{Or{a, a}, c}},
		{"not account=a and lines>=3", And{Not{a}, c}},
		{"not not (account=a)", Not{Not{a}}},
		{"due=5", AmountTest{Field: Due, Operator: Equal, Value: 500}},
		{`due<="5.00"`, AmountTest{Field: Due, Operator: LessOrEqual, Value: 500}},
		{"exempt!=no", FlagTest{Operator: NotEqual, Value: false}},
		{`plan="and"`, PlanTest{Operator: Equal, Value: "and"}},
		{"region=Not", TextTest{Field: Region, Operator: Equal, Value: "Not"}},
		{`tax<"0.50"`, AmountTest{Field: Tax, Operator: Less, Value: 50}},
		{"due>5", AmountTest{Field: Due, Operator: Greater, Value: 500}},
		{"due >= 100", AmountTest{Field: Due, Operator: GreaterOrEqual, Value: 10000}},
		{"lines != 3", CountTest{Operator: NotEqual, Value: 3}},
		{"exempt != yes", FlagTest{Operator: NotEqual, Value: true}},
		{"account=a or not account=a and lines>=3", Or{a, And{Not{a}, c}}},
	}
	for _, tt := range tests {
		got, err := Parse(tt.text)
		if err != nil || !reflect.DeepEqual(got, tt.want) {
			t.Errorf("Parse(%q) = %#v, %v, want %#v", tt.text, got, err, tt.want)
		}
	}
}

func TestParseMistakes(t *testing.T) {
	tests := []struct{ text, want string }{
		{"", "1: expected a field"},
		{"   ", "4: expected a field"},
		{"and", "1: expected a field"},
		{`"due"=1`, "1: expected a field"},
		{"due=1 and", "10: expected a field"},
		{"()", "2: expected a field"},
		{"not", "4: expected a field"},
		{"= 1", "1: expected a field"},
		{"Due=1", "1: unknown field Due"},
		{"due", "4: expected an operator"},
		{"due 5", "5: expected an operator"},
		{"due~5", "4: ~ does not go with due"},
		{"exempt<yes", "7: < does not go with exempt"},
		{"plan>=a", "5: >= does not go with plan"},
		{"due~", "4: ~ does not go with due"},
		{"due=", "5: expected a value"},
		{"due=not", "5: expected a value"},
		{"due==5", "5: expected a value"},
		{"due=5.0", `5: bad value "5.0"`},
		{"due=-5", `5: bad value "-5"`},
		{"lines=5.00", `7: bad value "5.00"`},
		{"exempt=maybe", `8: bad value "maybe"`},
		{"region=and", "8: expected a value"},
		{`exempt = "y\"n"`, `10: bad value "y"n"`},
		{"(due=1", "7: expected )"},
		{"(due=1 due=2)", "8: expected )"},
		{"due=1)", "6: expected and, or or the end"},
		{"due=1 not due=1", "7: expected and, or or the end"},
		// Mistakes in the tokens come first, wherever they are.
		{"colour = !", "10: unexpected character"},
		{"colour = red &", "14: unexpected character"},
		{"due ! 5", "5: unexpected character"},
		{`name = "a\n"`, "8: malformed quote"},
		{"colour = \t", "10: unexpected character"},
		{`colour = "x`, "10: malformed quote"},
		{`colour = "\x" !`, "10: malformed quote"},
	}
	for _, tt := range tests {
		_, err := Parse(tt.text)
		if err == nil || strings.TrimPrefix(err.Error(), "bad filter at ") != tt.want {
			t.Errorf("Parse(%q) gives %v, want %s", tt.text, err, tt.want)
		}
	}
}
