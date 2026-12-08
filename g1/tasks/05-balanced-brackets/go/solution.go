package g1task

var closerOf = map[byte]byte{'(': ')', '[': ']', '{': '}'}

func FirstError(text string) (index int, ok bool) {
	type openBracket struct {
		index  int
		closer byte
	}
	var open []openBracket
	for i := 0; i < len(text); i++ {
		c := text[i]
		if closer, isOpener := closerOf[c]; isOpener {
			open = append(open, openBracket{i, closer})
			continue
		}
		if c != ')' && c != ']' && c != '}' {
			continue
		}
		if len(open) == 0 || open[len(open)-1].closer != c {
			return i, true
		}
		open = open[:len(open)-1]
	}
	if len(open) > 0 {
		return open[0].index, true
	}
	return 0, false
}

func IsBalanced(text string) bool {
	_, bad := FirstError(text)
	return !bad
}
