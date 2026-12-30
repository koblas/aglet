# Usage that arrives late

Some meters report weeks after the fact. Today such usage lands on an invoice that the customer has
long since had. An invoice must not change after its month, so late usage has to be charged later.

A `use` record gets an optional field `known`, a `date`, the last of its fields: the day we learned of
it. The default is its `on`. A day before `on` is a `bad known`. For a repeat, `known` must agree too,
with the default filled in.

- The usage lines of the invoice for a month are worked out from the records known by the last day of
  that month. The others are left out of them as if they were not there.
- A new kind of line, `correction`, makes up for it. The **cost** of a plan in an earlier month `M` is
  the sum of the account's usage and minimum lines for that plan in `M`, worked out from the records
  known by the last day of the month of the invoice at hand. What was **billed** for them is the sum of
  those lines on the invoice for `M` and of the corrections for that plan and `M` on the invoices since.
  When the cost is above what was billed, the invoice at hand has a correction line for the difference.
  When it is not, there is no line, and nothing is given back.
- Correction lines stand after the lines of all parts and before the extra lines, by `M` and then by
  the plan's id. The text is `<plan name>: correction for <M>`. In `explain` a line has the three steps
  `cost <cost>`, `billed <billed>` and `short <amount>`.
- A correction is a line like any other: a month with nothing else has an invoice for it, and coupons,
  tax and credit are those of the invoice it stands on. It is in the coupon scopes `all` and `usage`,
  and it is a line of its plan, for the field `plan` of a filter too.
- `report revenue` and the journal count it as usage. `compare` has a row `correction <plan>` for each
  plan by its id, after the `minimum` rows. In `report usage` it is left out, as minimum lines are.
- Alerts, and everything that counts usage records, go by `on` alone, as they do now.

Without a `known` in the input nothing changes.
