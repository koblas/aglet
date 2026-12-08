# Run-length encoding

Write `encode` and `decode` for a run-length encoding of text.

- `encode` replaces every maximal run of one repeated character with the run's length in decimal
  followed by the character: `"aaabcc"` becomes `"3a1b2c"`. Every run is written with its count,
  a run of one included. The empty text encodes to the empty text.
- `encode` is only called with text that holds no digit `0`–`9`.
- `decode` reverses it. Its input is a sequence of groups, each a count followed by one
  character that is not a digit. A count is one or more digits `0`–`9`, with no leading `0`, so
  its value is at least 1. A group stands for its character repeated count times, and the result
  is the groups' expansions in order. Groups need not be maximal: `"2a1a"` decodes to `"aaa"`.
- `decode` reports absence when its input is not such a sequence: a character with no count
  before it, a count that starts with `0`, or digits at the end with no character after them.
  The empty text decodes to the empty text (no groups).
- All text is ASCII, and no count in a test exceeds 1000.

Examples:

- `encode("aaabcc")` gives `"3a1b2c"`.
- `encode("  !!")` gives `"2 2!"`.
- `decode("12x1y")` gives `"xxxxxxxxxxxxy"`.
- `decode("3a2")` and `decode("ab")` and `decode("03a")` are absent.

## AGL

```agl
fn encode(text: String) -> String

fn decode(text: String) -> Option<String>
```

## Go

```go
func Encode(text string) string

// Decode returns ok false when text is malformed.
func Decode(text string) (decoded string, ok bool)
```
