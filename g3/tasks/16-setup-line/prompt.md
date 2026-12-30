# A setup charge

A plan can cost something once, at the start.

A `plan` gets an optional field `setup`, a `money` with the default `0.00`, the last of its fields. It
gives a fifth kind of invoice line, `setup`.

- Each `subscribe` event gives a setup line in the month of its date, with the `setup` of the plan it
  names as the amount, whatever the seats. There is none when that is 0. It does not matter that the
  day is a trial day, or that the subscription ended on the day it began.
- The setup lines of an invoice come first, before the lines of all parts, in the order of the events.
- Its text is `<plan name>: setup`. In `explain` it has one step, `setup <date> = <amount>`.
- For coupons it is in the scopes `all` and `fees`.
- It is a line of its plan: for the field `plan` of a filter, and in `report revenue`, which has a
  column `setup` after `fees` that is part of `total`.
- In `journal.txt` the sum of the setup lines is a posting `credit revenue-setup` after `revenue-fees`,
  left out when it is 0.
- `compare` has a row `setup <plan>` for each plan by its id, after the `fee` rows.
