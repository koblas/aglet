package options

import (
	"reflect"
	"strings"
	"testing"

	"tariff/internal/calendar"
	"tariff/internal/report"
)

func TestParse(t *testing.T) {
	march, _ := calendar.ParsePeriod("2026-03")
	tests := []struct {
		args string
		want Options
	}{
		{"check d", Options{Command: Check{}, Dir: "d", Jobs: 4}},
		{"--jobs 1 check --verbose d --jobs 64", Options{Command: Check{}, Dir: "d", Jobs: 64, Verbose: true}},
		{"bill d 2026-03", Options{Command: Bill{march}, Dir: "d", Jobs: 4}},
		{"report d 2026-03 tax --format csv", Options{Command: Report{march, report.Tax}, Dir: "d", Jobs: 4, Format: CSV}},
		{"--jobs 8 bill --verbose d 2026-03", Options{Command: Bill{march}, Dir: "d", Jobs: 8, Verbose: true}},
		{"invoice d 2026-03 a", Options{Command: Invoice{march, "a"}, Dir: "d", Jobs: 4}},
		{"explain d 2026-03 a", Options{Command: Explain{march, "a"}, Dir: "d", Jobs: 4}},
		{"compare d 2026-03 -a --format json", Options{Command: Compare{march, "-a"}, Dir: "d", Jobs: 4, Format: JSON}},
		{"report d 2026-03 tax --format csv --format text", Options{Command: Report{march, report.Tax}, Dir: "d", Jobs: 4}},
		{"history d 2026-03 a --format csv", Options{Command: History{march, "a"}, Dir: "d", Jobs: 4, Format: CSV}},
		{"remind d 2026-03 --jobs 0064", Options{Command: Remind{march}, Dir: "d", Jobs: 64}},
	}
	for _, tt := range tests {
		got, err := Parse(strings.Fields(tt.args))
		if err != nil || !reflect.DeepEqual(got, tt.want) {
			t.Errorf("%s: got %+v, %v, want %+v", tt.args, got, err, tt.want)
		}
	}
}

func TestMistakesComeInOrder(t *testing.T) {
	const jobs, format = "--jobs needs a whole number from 1 to 64", "--format needs text, csv or json"
	tests := []struct{ args, want string }{
		{"--jobs 0 --quiet", "unknown option: --quiet"},
		{"--jobs=4 check d", "unknown option: --jobs=4"},
		{"-- check d", "unknown option: --"},
		{"--format x --jobs 0", jobs},
		{"check d --jobs", jobs},
		{"--jobs --verbose check d", jobs},
		{"--jobs 0 --jobs 1 check d", jobs},
		{"--jobs +5 check d", jobs},
		{"--jobs 65 check d", jobs},
		{"--jobs four check d", jobs},
		{"--jobs 0 --format x --quiet", "unknown option: --quiet"},
		{"--format x", format},
		{"check d --format", format},
		{"find --format", format},
		{"--verbose", "no command"},
		{"print --format csv", "unknown command: print"},
		{"check --format text", "--format does not go with check"},
		{"check", "check needs 1 arguments, got 0"},
		{"bill d", "bill needs 2 arguments, got 1"},
		{"bill d 2026-13 x", "bill needs 2 arguments, got 3"},
		{"report d 2026-13", "report needs 3 arguments, got 2"},
		{"report d 2026-13 sales", "not a period: 2026-13"},
		{"report d 2026-03 sales", "unknown report: sales"},
		{"find d 2026-13 !", "not a period: 2026-13"},
		{"find d 2026-03 !", "bad filter at 1: unexpected character"},
		{"find d 2026-03 x", "bad filter at 1: unknown field x"},
	}
	for _, tt := range tests {
		if _, err := Parse(strings.Fields(tt.args)); err == nil || err.Error() != tt.want {
			t.Errorf("%s: got %v, want %s", tt.args, err, tt.want)
		}
	}
}

func TestAnEmptyNumberOfJobs(t *testing.T) {
	if _, err := Parse([]string{"check", "d", "--jobs", "", "--jobs", "2"}); err == nil || err.Error() != "--jobs needs a whole number from 1 to 64" {
		t.Errorf("got %v", err)
	}
}
