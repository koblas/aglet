# Refunds

Sometimes we send money back. There is a new event:

| Event | Further fields | Means |
| --- | --- | --- |
| `refund` | `amount` money, `note`? text (none) | Money of the account that we sent back |

- A refund takes from the account's payments. In a standing, the money there is to pay invoices with is
  the payments dated up to its day less the refunds dated up to its day, and never below 0. It then
  pays the invoices oldest first as before, and what is left is prepaid. So an invoice that a payment
  had paid can be open again.
- `history` has a row `refund` with the note, or an empty cell, as `detail` and the amount without a
  sign. The balance rises by it.
- `check` counts it among the `events`. It gives no invoice line and no credit.
