package g1task

import "sort"

func lettersKey(word string) string {
	b := []byte(word)
	sort.Slice(b, func(i, j int) bool { return b[i] < b[j] })
	return string(b)
}

func AnagramGroups(words []string) [][]string {
	byKey := map[string][]string{}
	for _, w := range words {
		k := lettersKey(w)
		byKey[k] = append(byKey[k], w)
	}
	groups := make([][]string, 0, len(byKey))
	for _, g := range byKey {
		sort.Strings(g)
		groups = append(groups, g)
	}
	sort.Slice(groups, func(i, j int) bool {
		if len(groups[i]) != len(groups[j]) {
			return len(groups[i]) > len(groups[j])
		}
		return groups[i][0] < groups[j][0]
	})
	return groups
}
