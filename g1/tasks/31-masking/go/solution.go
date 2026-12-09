package g1task

import "strings"

func Splice(text string, from int, to int, insert string) string {
	start := min(max(from, 0), len(text))
	end := min(max(to, start), len(text))
	return text[:start] + insert + text[end:]
}

func Mask(text string, keepStart int, keepEnd int, symbol string) string {
	from := max(keepStart, 0)
	hidden := len(text) - max(keepEnd, 0) - from
	if hidden <= 0 {
		return text
	}
	return Splice(text, from, from+hidden, strings.Repeat(symbol, hidden))
}

func MaskBetween(text string, open string, close string, symbol string) string {
	at := strings.Index(text, open)
	if at < 0 {
		return text
	}
	from := at + len(open)
	length := strings.Index(text[from:], close)
	if length < 0 {
		return text
	}
	return Splice(text, from, from+length, Mask(text[from:from+length], 0, 0, symbol))
}

func MaskEmail(address string, keep int, symbol string) string {
	at := strings.Index(address, "@")
	if at < 0 {
		return address
	}
	return Splice(address, 0, at, Mask(address[:at], keep, 0, symbol))
}

func MaskFields(line string, separator string, fields []int, symbol string) string {
	parts := strings.Split(line, separator)
	for _, i := range fields {
		if i >= 0 && i < len(parts) {
			parts[i] = Mask(parts[i], 0, 0, symbol)
		}
	}
	return strings.Join(parts, separator)
}
