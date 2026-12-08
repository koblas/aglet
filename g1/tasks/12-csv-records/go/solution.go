package g1task

import (
	"fmt"
	"strings"
)

type Person struct {
	Name  string
	Age   int
	Email string
}

type Problem interface{ isProblem() }

type WrongFieldCount struct{ Found int }

type EmptyName struct{}

type BadAge struct{ Text string }

type BadEmail struct{ Text string }

func (WrongFieldCount) isProblem() {}
func (EmptyName) isProblem()       {}
func (BadAge) isProblem()          {}
func (BadEmail) isProblem()        {}

type CsvError struct {
	Line    int
	Problem Problem
}

func (e CsvError) Error() string { return fmt.Sprintf("line %d: %#v", e.Line, e.Problem) }

func parseAge(text string) (int, bool) {
	if len(text) == 0 || len(text) > 3 {
		return 0, false
	}
	age := 0
	for _, c := range text {
		if c < '0' || c > '9' {
			return 0, false
		}
		age = age*10 + int(c-'0')
	}
	return age, age <= 150
}

func validEmail(text string) bool {
	parts := strings.Split(text, "@")
	if len(parts) != 2 || parts[0] == "" {
		return false
	}
	d := parts[1]
	return strings.Contains(d, ".") && !strings.HasPrefix(d, ".") && !strings.HasSuffix(d, ".")
}

func parseRow(fields []string) (Person, Problem) {
	if len(fields) != 3 {
		return Person{}, WrongFieldCount{len(fields)}
	}
	if fields[0] == "" {
		return Person{}, EmptyName{}
	}
	age, ok := parseAge(fields[1])
	if !ok {
		return Person{}, BadAge{fields[1]}
	}
	if !validEmail(fields[2]) {
		return Person{}, BadEmail{fields[2]}
	}
	return Person{fields[0], age, fields[2]}, nil
}

func ParsePeople(lines []string) ([]Person, error) {
	var people []Person
	first := true
	for i, line := range lines {
		if strings.TrimSpace(line) == "" {
			continue
		}
		fields := strings.Split(line, ",")
		for j := range fields {
			fields[j] = strings.TrimSpace(fields[j])
		}
		header := first && len(fields) == 3 && fields[0] == "name" && fields[1] == "age" && fields[2] == "email"
		first = false
		if header {
			continue
		}
		person, problem := parseRow(fields)
		if problem != nil {
			return nil, CsvError{i + 1, problem}
		}
		people = append(people, person)
	}
	return people, nil
}
