# Billing from another day than the first

Some customers want their billing month to start on the day they choose.

An `account` gets an optional field `day`, a `count 1..28` with the default 1, the last of its fields.
The account's period `YYYY-MM` starts on that day of that month and ends on the day before that day of
the next month. With `day=15`, the period `2026-03` is 15 March to 14 April, and 3 March is in
`2026-02`.

Wherever SPEC.md speaks of a month of an account, or of a day in one, it now means that account's
period: for its lines and its `D`, its extras, coupons and their `months`, its credit, its alerts and
its usage records in the reports and in `bill`. Its invoice is issued on the first day after the
period, and its standing is taken on the day the invoice for the period asked for is or would be issued.

`<period>` on the command line is one name for all accounts, each with its own days. Numbers are
given as before among the accounts with an invoice of that name.

Without a `day` in the input nothing changes.
