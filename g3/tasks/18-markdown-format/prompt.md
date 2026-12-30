# Tables in Markdown

`--format` has a fourth value, `md`, for tables that are pasted into a wiki. As with `csv` and `json`,
only the table is printed, without the line above it that `history` has, and without the `total` row.

- The first line has the names of the columns, the second a mark for each: `---`, or `---:` for a
  column that the text table aligns to the right. Then comes a line for each row.
- Every line starts with `|` and has ` <cell> |` for each cell: `| plan | fees |`. An empty cell is
  nothing between its two spaces, `|  |`. Cells are not filled up to a width.
- In a cell each `|` is written `\|`. Nothing else is escaped.
- `change` in `compare` has no `+`, as in `csv`.
- The message for a wrong value is now `--format needs text, csv, json or md`.
