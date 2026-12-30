# A report on coupons

There is a sixth report, `coupons`: what the coupons cost us in a period.

- It has a row for each coupon that gives a discount on at least one of the period's invoices, by id.
- The columns are `coupon`, `kind`, `invoices` and `amount`: its id, its kind (`percent` or `amount`),
  the number of invoices it gives a discount on, and the sum of those discounts, without a sign.
- In the `total` row `kind` is empty, `invoices` counts the invoices with a discount, each once, and
  `amount` is the sum of all discounts.
- A discount of 0 is no discount, as on an invoice.
- `--format` goes with it as with the other reports.
