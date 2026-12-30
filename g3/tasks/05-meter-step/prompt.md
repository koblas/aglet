# Meters that count in steps

Some of what we meter is sold by the ten or the hundred, and a started step costs a whole one.

A `meter` gets an optional field `step`, a `count 1..` with the default 1, the last of its fields.

- The billable quantity of a usage line, which is what is left after the allowance, is rounded up to
  the next multiple of the step. That is the quantity that is priced, that `report usage` adds up as
  `billable`, and that `explain` shows in the steps of the model.
- In `explain` the step `billable <n>` keeps the quantity before it is rounded up. When the meter's
  step is not 1, a line `step <step> = <rounded>` follows it, also when nothing had to be rounded.
- The quantity and the allowance in the text of a line stay as they are.
