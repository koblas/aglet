# Text table

Lay out rows of text cells as a plain-text table with aligned columns. All text is ASCII, and a
text's width is its length in characters.

- `pad(text, width, fill, right_align)` brings `text` up to `width` characters by adding copies of
  `fill`, a one-character string: before the text when `right_align` is true, after it otherwise.
  A text already `width` characters or longer is returned unchanged.
- `row(cells, widths, separator, right_align)` pads each cell with spaces to the width at the
  same position in `widths`, on the side `right_align` asks for, and joins the padded cells with
  `separator` between them. `cells` and `widths` always have the same length; with no cells the
  row is the empty string.
- `table(header, rows, separator, rule, right_align)` returns the lines of a table. Every row has
  as many cells as the header. The width of a column is that of its widest cell, the header's
  included. The lines are, in order:
  1. the header row, always left-aligned (padded after the text), whatever `right_align` says;
  2. a rule line: for each column, `rule` (a one-character string) repeated to the column's
     width, joined with `separator`;
  3. one line per row, in order, aligned as `right_align` asks.

Nothing is trimmed: padding at the end of a line stays.

Example: `table(["item", "qty"], [["apple", "3"], ["fig", "12"]], " | ", "-", true)` gives

```text
item  | qty
----- | ---
apple |   3
  fig |  12
```

## AGL

```agl
fn pad(text: String; width: Int, fill: String, right_align: Bool) -> String

fn row(cells: List<String>; widths: List<Int>, separator: String, right_align: Bool) -> String

fn table(header: List<String>, rows: List<List<String>>; separator: String, rule: String, right_align: Bool)
  -> List<String>
```

## Go

```go
func Pad(text string, width int, fill string, rightAlign bool) string

func Row(cells []string, widths []int, separator string, rightAlign bool) string

func Table(header []string, rows [][]string, separator string, rule string, rightAlign bool) []string
```
