# Our tax number on the invoice

In most regions an invoice with tax must carry the number we are registered under.

A `tax` gets an optional field `number`, a `text`, the last of its fields.

- An invoice that shows a tax row and whose region has a number has a line `tax no   <number>` after
  `payable`. An exempt account's invoice has none, nor has one in a region without a number.
- `report tax` has a text column `number` after `rate`. The cell is empty for a region without a
  `tax` or without a number, and in the `total` row.
- In `journal.txt` the first line of an invoice, `<number> <account>`, gets ` tax <tax number>` at its
  end when the invoice shows the number.
