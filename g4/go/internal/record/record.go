// Package record splits a line of input into a record kind and its fields.
package record

import (
	"strings"

	"tariff/internal/problem"
)

// Record is one line of input. Its field names differ from each other.
type Record struct {
	Kind   string
	Fields []Field
}

// Field is a name and its value, unquoted.
type Field struct {
	Name  string
	Value string
}

// Key names something that a record defines or refers to. Kind is the kind
// of record that defines it.
type Key struct {
	Kind string
	ID   string
}

const (
	lowerLetters = "abcdefghijklmnopqrstuvwxyz"
	nameLetters  = lowerLetters + "_"
)

// IsBlank reports whether a line holds no record: it is empty, only spaces, or
// a comment.
//
//profile:pure
func IsBlank(line string) bool {
	line = strings.TrimLeft(line, " ")
	return line == "" || line[0] == '#'
}

// Parse reads a line that is not blank.
//
//profile:pure
func Parse(line string) (Record, problem.Problem) {
	kind, rest := splitPrefix(strings.TrimLeft(line, " "), lowerLetters)
	if kind == "" || rest != "" && rest[0] != ' ' {
		return Record{}, problem.NoKind{}
	}
	rec := Record{Kind: kind}
	for {
		rest = strings.TrimLeft(rest, " ")
		if rest == "" {
			break
		}
		field, length, ok := parseField(rest)
		if !ok {
			return Record{}, problem.MalformedField{Column: len(line) - len(rest) + 1}
		}
		rec.Fields = append(rec.Fields, field)
		rest = rest[length:]
	}
	seen := make(map[string]bool, len(rec.Fields))
	for _, f := range rec.Fields {
		if seen[f.Name] {
			return Record{}, problem.RepeatedField{Name: f.Name}
		}
		seen[f.Name] = true
	}
	return rec, nil
}

// parseField reads the field that s starts with, and its length in s.
func parseField(s string) (Field, int, bool) {
	name, rest := splitPrefix(s, nameLetters)
	if name == "" || !strings.HasPrefix(rest, "=") {
		return Field{}, 0, false
	}
	rest = rest[1:]
	var value string
	if strings.HasPrefix(rest, `"`) {
		text, length, ok := Unquote(rest)
		if !ok {
			return Field{}, 0, false
		}
		value, rest = text, rest[length:]
	} else {
		end := strings.IndexAny(rest, ` "`)
		if end < 0 {
			end = len(rest)
		}
		if end == 0 {
			return Field{}, 0, false
		}
		value, rest = rest[:end], rest[end:]
	}
	if rest != "" && rest[0] != ' ' {
		return Field{}, 0, false
	}
	return Field{Name: name, Value: value}, len(s) - len(rest), true
}

// Unquote reads the quoted text that s starts with. It returns the text
// without its quotes and escapes, and its length in s with them. It fails when
// the text has no end or escapes anything but a quote or a backslash.
//
//profile:pure
func Unquote(s string) (text string, length int, ok bool) {
	var b strings.Builder
	for i := 1; i < len(s); i++ {
		switch s[i] {
		case '"':
			return b.String(), i + 1, true
		case '\\':
			i++
			if i == len(s) || s[i] != '"' && s[i] != '\\' {
				return "", 0, false
			}
		}
		b.WriteByte(s[i])
	}
	return "", 0, false
}

// splitPrefix cuts s after its leading bytes that are in set.
func splitPrefix(s, set string) (prefix, rest string) {
	rest = strings.TrimLeft(s, set)
	return s[:len(s)-len(rest)], rest
}
