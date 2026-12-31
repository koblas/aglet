package record

import (
	"reflect"
	"testing"

	"tariff/internal/problem"
)

func TestIsBlank(t *testing.T) {
	for line, want := range map[string]bool{
		"": true, "   ": true, "# note": true, "  # note": true, "\t": false, "plan": false, "=": false,
	} {
		if got := IsBlank(line); got != want {
			t.Errorf("IsBlank(%q) = %t", line, got)
		}
	}
}

func TestParse(t *testing.T) {
	tests := []struct {
		line string
		want Record
	}{
		{"use", Record{Kind: "use"}},
		{"  plan   id=pro  ", Record{Kind: "plan", Fields: []Field{{"id", "pro"}}}},
		{`plan name="Pro \"plus\" \\" fee="49.00"`, Record{Kind: "plan", Fields: []Field{{"name", `Pro "plus" \`}, {"fee", "49.00"}}}},
		{`plan name=""`, Record{Kind: "plan", Fields: []Field{{"name", ""}}}},
		{`plan a=b=c x_y=\#`, Record{Kind: "plan", Fields: []Field{{"a", "b=c"}, {"x_y", `\#`}}}},
		{"plan a=b\tc", Record{Kind: "plan", Fields: []Field{{"a", "b\tc"}}}},
	}
	for _, tt := range tests {
		got, wrong := Parse(tt.line)
		if wrong != nil || !reflect.DeepEqual(got, tt.want) {
			t.Errorf("Parse(%q) = %+v, %v, want %+v", tt.line, got, wrong, tt.want)
		}
	}
}

func TestParseProblems(t *testing.T) {
	tests := []struct {
		line string
		want problem.Problem
	}{
		{"\t", problem.NoKind{}},
		{"Plan id=a", problem.NoKind{}},
		{"plan2 id=a", problem.NoKind{}},
		{"id=a", problem.NoKind{}},
		{"plan id", problem.MalformedField{Column: 6}},
		{`meter  id=disk name="Disk"unit=gb`, problem.MalformedField{Column: 16}},
		{"plan id= a", problem.MalformedField{Column: 6}},
		{"=x", problem.NoKind{}},
		{"\tmeter", problem.NoKind{}},
		{"  plan  id=", problem.MalformedField{Column: 9}},
		{"plan =a", problem.MalformedField{Column: 6}},
		{"plan id =a", problem.MalformedField{Column: 6}},
		{"plan ID=a", problem.MalformedField{Column: 6}},
		{`plan id=a"b`, problem.MalformedField{Column: 6}},
		{`plan id="a"b`, problem.MalformedField{Column: 6}},
		{`plan id="a`, problem.MalformedField{Column: 6}},
		{`plan id="a\`, problem.MalformedField{Column: 6}},
		{`plan id="a\n"`, problem.MalformedField{Column: 6}},
		{"plan\tid=a", problem.NoKind{}},
		{"plan b=1 a=1 a=2 b=2", problem.RepeatedField{Name: "a"}},
		{"plan a=1 b=2 b=3 a=4", problem.RepeatedField{Name: "b"}},
		{"plan a=1 a=2 b", problem.MalformedField{Column: 14}},
	}
	for _, tt := range tests {
		if _, got := Parse(tt.line); got != tt.want {
			t.Errorf("Parse(%q) gives %v, want %v", tt.line, got, tt.want)
		}
	}
}

func TestUnquoteStopsAtTheEnd(t *testing.T) {
	text, length, ok := Unquote(`"a \"b\"" rest`)
	if text != `a "b"` || length != 9 || !ok {
		t.Errorf("got %q, %d, %t", text, length, ok)
	}
}
