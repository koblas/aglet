# Prices that change on a day

Until now a new price meant a new plan. Prices should be able to change from a day on, and customers
should be able to keep their old ones for a while.

In `catalog.txt`:

| Kind | Fields, in order |
| --- | --- |
| `price` | `plan` id, `from` date, `fee`? money, `minimum`? money, at least one of the last two |
| `charge` | as before, with `from`? date (none) between `model` and the model's fields |
| `plan` | as before, then `hold`? count 0..3650 (0) |

A `price` with neither field has the problem `missing field: fee`. The key of a `price` is
`<plan>/<from>`, and that of a `charge` with a `from` is `<plan>/<meter>/<from>`. `check` does not count
`price` lines, and counts every `charge` line.

- **In force.** On a day, the fee of a plan is that of the plan's latest `price` line, by `from`, that
  gives a fee and whose `from` is that day or before. With no such line it is the fee of the `plan`
  line. The same goes for the minimum by itself. The charge for a plan and a meter is the latest whose
  `from` is that day or before; one without `from` is earlier than all others. There may be none yet.
- **Hold.** An account that takes a plan keeps, for the first `hold` days, what is in force for that
  plan on the day it takes it. After that it has what is in force on each day. It takes a plan with
  `subscribe`, and with a `change` to a plan other than the one it has. Any other `change` leaves the
  hold as it is.
- **Segments.** A segment is also cut on each day on which its fee, its minimum or one of its charges
  comes from another line of the catalog than on the day before, or a charge appears. It is a cut like
  that of a `change` that changes nothing, but it is no event. Trials go on over it.
- Everything about a segment, whether usage is unrated too, goes by what it has in force. Usage lines
  stand in the order of the `charge` lines that they come from.

Without the new fields and lines in the input nothing changes.
