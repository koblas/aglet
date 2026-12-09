package g1task

import "strings"

func Pad(text string, width int, fill string, rightAlign bool) string {
	missing := width - len(text)
	if missing <= 0 {
		return text
	}
	padding := strings.Repeat(fill, missing)
	if rightAlign {
		return padding + text
	}
	return text + padding
}

func Row(cells []string, widths []int, separator string, rightAlign bool) string {
	out := make([]string, 0, len(cells))
	for i, cell := range cells {
		out = append(out, Pad(cell, widths[i], " ", rightAlign))
	}
	return strings.Join(out, separator)
}

func Table(header []string, rows [][]string, separator string, rule string, rightAlign bool) []string {
	widths := make([]int, len(header))
	rules := make([]string, len(header))
	for i, name := range header {
		widths[i] = len(name)
		for _, cells := range rows {
			widths[i] = max(widths[i], len(cells[i]))
		}
		rules[i] = Pad("", widths[i], rule, false)
	}
	out := []string{Row(header, widths, separator, false), strings.Join(rules, separator)}
	for _, cells := range rows {
		out = append(out, Row(cells, widths, separator, rightAlign))
	}
	return out
}
