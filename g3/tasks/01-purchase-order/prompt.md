# A purchase order on the account

Some customers want their own order number on what we send them.

An `account` gets an optional field `po`, a `text`, the last of its fields. Without it the account has none.

- `invoice`, and so `invoices.txt`, shows it on a line of its own after `payable`, as in
  `order    PO-2026/77`. An account without one has no such line.
- `find` has a column `po` between `region` and `lines`. It is a text column; the cell is empty for an
  account without one, and in the `total` row.
- A filter has a field `po` that works as `name` does. For an account without one its text is empty,
  so `po = ""` picks the invoices of the accounts that have none.

`explain`, `history`, `remind` and the reports stay as they are.
