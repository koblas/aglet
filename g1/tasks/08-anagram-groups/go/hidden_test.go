package g1task

import (
	"reflect"
	"testing"
)

func hiddenCheck(t *testing.T, words []string, want [][]string) {
	t.Helper()
	got := AnagramGroups(words)
	if len(got) == 0 && len(want) == 0 {
		return
	}
	if !reflect.DeepEqual(got, want) {
		t.Errorf("AnagramGroups(%q) = %q, want %q", words, got, want)
	}
}

func TestClassic(t *testing.T) {
	words := []string{"tea", "eat", "tan", "ate", "nat", "bat"}
	hiddenCheck(t, words, [][]string{{"ate", "eat", "tea"}, {"nat", "tan"}, {"bat"}})
}

func TestRepeatedWordsStay(t *testing.T) {
	hiddenCheck(t, []string{"b", "a", "b"}, [][]string{{"b", "b"}, {"a"}})
}

func TestEmpty(t *testing.T) {
	hiddenCheck(t, []string{}, nil)
}

func TestSingletonsAlphabetical(t *testing.T) {
	hiddenCheck(t, []string{"dog", "cat", "bird"}, [][]string{{"bird"}, {"cat"}, {"dog"}})
}

func TestLetterCountsMatter(t *testing.T) {
	hiddenCheck(t, []string{"aab", "abb", "bab", "aba"}, [][]string{{"aab", "aba"}, {"abb", "bab"}})
}

func TestSizesAndPrefixes(t *testing.T) {
	words := []string{"abc", "ab", "ba", "b", "cab", "bca"}
	hiddenCheck(t, words, [][]string{{"abc", "bca", "cab"}, {"ab", "ba"}, {"b"}})
}

func TestTiesByFirstWord(t *testing.T) {
	hiddenCheck(t, []string{"ba", "ca", "ba", "ac"}, [][]string{{"ac", "ca"}, {"ba", "ba"}})
}

func TestLongerWords(t *testing.T) {
	words := []string{"listen", "silent", "enlist", "google", "inlets", "banana", "gogole"}
	hiddenCheck(t, words, [][]string{{"enlist", "inlets", "listen", "silent"}, {"gogole", "google"}, {"banana"}})
}
