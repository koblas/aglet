# Balanced brackets

Write `first_error`, which finds where the brackets in a text stop being balanced, and
`is_balanced`.

- The brackets are three pairs: `(` and `)`, `[` and `]`, `{` and `}`. Every other character
  is ignored.
- Read the text left to right, keeping the opening brackets that are not closed yet. An opening
  bracket is added to them. A closing bracket closes the most recently added one that is still
  open, which must be of its own pair.
- `first_error` gives the index of the first character where this fails:
  - a closing bracket when no bracket is open, or when the most recent open bracket is of
    another pair: the index of that closing bracket;
  - otherwise, when the text ends with brackets still open: the index of the earliest of them
    (the one furthest left).
  When the text is balanced, the result is absent.
- Indexes count characters from 0. All text is ASCII.
- `is_balanced` is true exactly when `first_error` is absent.

Examples:

- `first_error("a(b[c]d)e")` is absent.
- `first_error("(]")` gives `1`; `first_error("x(()")` gives `1`.

## AGL

```agl
fn first_error(text: String) -> Option<Natural>

fn is_balanced(text: String) -> Bool
```

## Go

```go
// FirstError returns ok false when text is balanced.
func FirstError(text string) (index int, ok bool)

func IsBalanced(text string) bool
```
