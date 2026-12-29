# Group the digits of large amounts

Large amounts are hard to read.

There is a new option `--group`, without a value, that goes with every command. With it every amount
printed as text has a `,` between each three digits before the point: `1,204.50`, `-1,000,000.00`,
`+12,000.00`.

- This holds for all amounts of every command, for the steps of `explain`, the paragraph and the
  table of a letter, and the two files that `bill` writes.
- Counts, quantities, days, rates and percentages stay as they are. So do amounts that are part of a
  text from the input.
- `--format csv` and `json` print amounts without the `,`, with or without the option.
- Amounts are read as before, in the input and in filters: `due > 1,000.00` is no filter.

The choice must be passed to the code that prints. Do not keep it in a global or mutable static.
