# Meters that count records and days

A meter's `agg` can be two more things than `sum`, `max` and `last`:

- `count`: the quantity is the number of counted records, whatever their `qty`.
- `days`: the quantity is the number of different days with a counted record.

A record with a `qty` of 0 is a record like any other. `explain` still lists every counted record,
followed by `count = <quantity>` or `days = <quantity>`. The rest goes as for the other three. An
alert still adds up the `qty` values, whatever the `agg`.
