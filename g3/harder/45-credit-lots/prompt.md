# Credit that runs out

Credit is one pot today. We want to give credit that has to be used by a day, or only for some costs.

A `credit` event gets two more optional fields at the end: `expires`, a `date` (none), and `scope`, one
of `all`, `fees`, `usage` (`all`). An `expires` that is not after the event's `on` is a `bad expires`.

- Each `credit` event is now a credit of its own, with what is left of it. An invoice can use a credit
  that is dated up to the last day of its month and whose `expires`, if it has one, is after that day.
- An invoice uses the credits that expire first before the others, those with no `expires` last, and
  of equals the one whose event comes first. From each it takes as much as it can, until `total` is
  covered.
- What an invoice takes from all credits of the scope `fees` together is no more than the sum of its
  fee lines, and from all of the scope `usage` no more than the sum of its usage and minimum lines,
  both before discounts. A credit that cannot be used in full is passed over for the rest, and the next
  one is tried.
- On the invoice, in the journal and in the filters the credit used stays one amount.
- `history` has a row `expired` on the day a credit expires when something is left of it: the note, or
  an empty cell, as `detail`, and what is left, with `-` in front, as `amount`. The balance stays. On
  one date these rows come after invoices and before events, in the order of the credits' events.
- There is a sixth report, `credit`, with a row for each account that has a credit dated up to the last
  day of the period. Its columns are `account`, `granted`, `used`, `expired` and `left`, all amounts but
  the first: the sum of those credits, what the invoices up to the period used of them, what was left
  of those that expired by the day the period's invoices are issued, that day included, and the rest.
  It has a `total` row.

Without the new fields in the input all other output stays as it is.
