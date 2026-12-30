# One account pays for others

Large customers have several accounts and want a single invoice.

An `account` gets an optional field `payer`, an `id`, the last of its fields. It names the account that
pays for this one. An account with a payer is a **member** of its payer. An account that has a payer
cannot be one.

- **Problems.** In stage 2, after the ones that are there today: `no such payer: <id>` when no line
  defines that account, else `bad payer: "<id>"` when it is the account itself or an account that has a
  payer. The line at fault is the member's.
- **Invoices.** A member has no invoice of its own. Its lines stand on the invoice of its payer, which
  has one for a month when it or any of its members has a line. First come the payer's own lines, all
  as before, then those of each member, by the member's id, each member's in their usual order. The
  text of a member's line is `<member>: <text>`, with the member's id. Region, exemption, terms and
  number are the payer's.
- **Lines** are worked out for each account by itself: subscriptions, usage, allowances and minimums
  are not shared.
- **Coupons.** One that the payer redeemed counts on the lines of the payer and of all its members. One
  that a member redeemed counts only on the lines of that member. The payer's come first, then those
  of each member by its id.
- **Money.** The `credit` and `payment` events of a member are the payer's money, as if they were
  events of the payer.
- **`history`.** That of a payer also has the `credit` and `payment` events of its members. On one date
  they come after its own events, by the member's id. That of a member has all its own events, no
  invoices, and `0.00` as the balance of every row.
- **`report revenue`.** `accounts` counts the accounts whose lines they are, so a member counts as
  itself, also in the `total` row.

All other output follows from these rules and SPEC.md. Without a `payer` in the input nothing changes.
