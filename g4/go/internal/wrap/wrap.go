// Package wrap breaks paragraphs into lines.
package wrap

import "strings"

// Lines cuts a paragraph into words at its spaces and fills lines of at most
// width characters with them. A longer word has a line of its own.
//
//profile:pure
func Lines(paragraph string, width int) []string {
	words := strings.FieldsFunc(paragraph, func(r rune) bool { return r == ' ' })
	if len(words) == 0 {
		return nil
	}
	var lines []string
	line := words[0]
	for _, word := range words[1:] {
		if len(line)+1+len(word) > width {
			lines = append(lines, line)
			line = word
			continue
		}
		line += " " + word
	}
	return append(lines, line)
}
