# Days of grace

A few customers have agreed with us that we wait longer before we write.

An `account` gets an optional field `grace`, a `count 0..90` with the default 0, the last of its fields.

- The stage of the account goes by the days its most late open invoice is late, less the days of
  grace. The buckets of `report aging` go by the days it is late, as before.
- `report aging` has a column `grace`, a count, between `prepaid` and `stage`. It is empty in the
  `total` row.
- In a letter of `remind`, the table and `up to <n> days late` still tell the days without grace. The
  date in the letter, by which a `warning` asks for the money or on which a `suspend` ends the plan,
  is moved back by the days of grace.
