# Masking

Hide parts of a text before it is logged. All text is ASCII; positions count characters from 0,
and `symbol` is always a one-character string.

- `splice(text, from, to, insert)` replaces the characters from position `from` up to, but not
  including, position `to` with `insert`. Both positions are first brought into the text: one
  below 0 counts as 0 and one past the end as the text's length. If `to` is then less than
  `from`, it counts as `from`, so nothing is removed and `insert` goes in at `from`.
- `mask(text, keep_start, keep_end, symbol)` keeps the first `keep_start` and the last `keep_end`
  characters and replaces each character between them with `symbol`. A negative count is taken
  as 0. When the two counts leave nothing between them, the text is returned unchanged.
- `mask_between(text, open, close, symbol)` finds the first `open` in the text and the first
  `close` that starts after the end of that `open`, and replaces each character between the two
  with `symbol`. The marks themselves stay. When either is missing, the text is returned
  unchanged.
- `mask_email(address, keep, symbol)` masks the part of the address before its first `"@"`,
  keeping that part's first `keep` characters; a part of `keep` characters or fewer stays as it
  is. An address with no `"@"` is returned unchanged.
- `mask_fields(line, separator, fields, symbol)` splits the line at every `separator`, replaces
  every character of each field whose position (counted from 0) is in `fields` with `symbol`,
  and joins the fields with `separator` again. A position with no field is ignored.

Examples: `splice("abcdef", 2, 4, "-")` is `"ab-ef"`; `mask("secret", 1, 2, "#")` is `"s###et"`;
`mask_between("token=[abc123] ok", "[", "]", "*")` is `"token=[******] ok"`;
`mask_email("alice@example.com", 1, "*")` is `"a****@example.com"`; and
`mask_fields("ann,555-0101,NY", ",", [1], "*")` is `"ann,********,NY"`.

## AGL

```agl
fn splice(text: String; from: Int, to: Int, insert: String) -> String

fn mask(text: String; keep_start: Int, keep_end: Int, symbol: String) -> String

fn mask_between(text: String; open: String, close: String, symbol: String) -> String

fn mask_email(address: String; keep: Int, symbol: String) -> String

fn mask_fields(line: String; separator: String, fields: List<Int>, symbol: String) -> String
```

## Go

```go
func Splice(text string, from int, to int, insert string) string

func Mask(text string, keepStart int, keepEnd int, symbol string) string

func MaskBetween(text string, open string, close string, symbol string) string

func MaskEmail(address string, keep int, symbol string) string

func MaskFields(line string, separator string, fields []int, symbol string) string
```
