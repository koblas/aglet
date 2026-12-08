# Anagram groups

Write `anagram_groups`, which groups words that are anagrams of each other.

- Every word is one or more lower-case ASCII letters `a`–`z`.
- Two words are anagrams when they hold the same letters, each the same number of times: `"listen"`
  and `"silent"` are, `"aab"` and `"abb"` are not. A word is an anagram of itself.
- Every word of the input goes into exactly one group, the group of all its anagrams. A word that
  appears more than once in the input appears that many times in its group. A word with no other
  anagram is a group of one.
- Within a group the words are in ascending alphabetical order (plain letter-by-letter order, so
  `"ab"` comes before `"abc"` and both before `"b"`).
- Groups with more words come first. Groups of the same size are in ascending alphabetical order
  of their first word.
- The empty list gives no groups.

Examples:

- `anagram_groups(["tea", "eat", "tan", "ate", "nat", "bat"])` gives
  `[["ate", "eat", "tea"], ["nat", "tan"], ["bat"]]`.
- `anagram_groups(["b", "a", "b"])` gives `[["b", "b"], ["a"]]`.

## AGL

```agl
fn anagram_groups(words: List<String>) -> List<List<String>>
```

## Go

```go
func AnagramGroups(words []string) [][]string
```
