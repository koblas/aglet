# Tags on usage

Customers want to know which of their projects used what.

A usage record gets an optional field `tag`, an `id`, the last of its fields. An `alert` gets one too,
also last.

- The tag is one of the values that make a repeat: the same `id` with another tag, or with a tag where
  the first had none, is `usage <id> reused with other values`.
- `explain` prints the tag after the quantity in the step of a record that has one:
  `u-17 2026-03-04 120 web`.
- An alert with a tag watches only the records with that tag. One without a tag watches them all, as
  before.
- `report alerts` has a text column `tag` after `meter`, empty for an alert without one.

A tag is only a word. It needs no definition, and prices do not depend on it.
