# Dates the way the reader writes them

There is a new option `--dates <style>` that goes with every command. Its value is `iso`, the
default, or `dmy`.

- With `dmy` every date the program prints is written `31/03/2026`: day, month, year, with two, two
  and four digits. This holds for all commands and formats, `csv` and `json` included, for the
  paragraph of a letter, the detail of `history` and the files that `bill` writes.
- Periods stay `2026-03`, also in invoice numbers and in the names of directories.
- Dates are read as before, in the input. A text from the input is printed as it stands, also when it
  holds a date, and so is the value in a problem.
- Rows that go by date still go by date, not by its text.
- A value that is missing or is neither gives `--dates needs iso or dmy`. That is checked after
  the value of `--format`. It takes the next argument as its value, whatever it is, and of an option
  given twice the last counts, as with `--jobs`.

The style must be passed to the code that prints. Do not keep it in a global or mutable static.
