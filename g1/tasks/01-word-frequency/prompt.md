# Word frequency

Write `top_words`, which finds the most frequent words in a text.

- A word is a maximal run of ASCII letters (`a`–`z`, `A`–`Z`). Every other character separates
  words. Words are compared in lower case, and returned in lower case.
- Return the `n` most frequent words with their counts, most frequent first. Words with the same
  count are ordered alphabetically.
- Return fewer than `n` pairs when the text has fewer distinct words. `n` of 0 gives an empty
  list. `n` is never negative.

Examples:

- `top_words("the cat and the hat", 2)` gives `[("the", 2), ("and", 1)]`.
- `top_words("Go, go GO!", 5)` gives `[("go", 3)]`.

## AGL

```agl
fn top_words(text: String, n: Natural) -> List<(String, Int)>
```

## Go

```go
type WordCount struct {
	Word  string
	Count int
}

func TopWords(text string, n int) []WordCount
```
