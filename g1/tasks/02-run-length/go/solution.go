package g1task

import (
	"strconv"
	"strings"
)

func Encode(text string) string {
	var b strings.Builder
	start := 0
	for i := 0; i < len(text); i++ {
		if i+1 == len(text) || text[i+1] != text[i] {
			b.WriteString(strconv.Itoa(i + 1 - start))
			b.WriteByte(text[i])
			start = i + 1
		}
	}
	return b.String()
}

func isDigit(c byte) bool { return c >= '0' && c <= '9' }

func Decode(text string) (decoded string, ok bool) {
	var b strings.Builder
	countFrom := -1
	for i := 0; i < len(text); i++ {
		c := text[i]
		if countFrom < 0 {
			if c == '0' || !isDigit(c) {
				return "", false
			}
			countFrom = i
			continue
		}
		if !isDigit(c) {
			n, err := strconv.Atoi(text[countFrom:i])
			if err != nil {
				return "", false
			}
			b.WriteString(strings.Repeat(string(c), n))
			countFrom = -1
		}
	}
	if countFrom >= 0 {
		return "", false
	}
	return b.String(), true
}
