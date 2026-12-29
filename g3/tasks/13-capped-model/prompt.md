# A price model with a ceiling

There is a new price model `capped`: a flat rate that stops at a fixed amount.

| Model | Fields |
| --- | --- |
| `capped` | `rate` rate, `cap` money, `included`? count (0) |

- The amount is `round(q * rate / 10000)`, as for `flat`, but no more than `cap`. The cap is for one
  usage line and is not shortened for a part of a month.
- `explain` shows the step `capped <q> x <rate> = <amount>` with the amount before the cap. When the
  cap cut it, a step `cap <cap>` follows. An amount that comes to exactly the cap is not cut.

Everything that goes for the other models, such as the allowance and the problems of a `charge` line,
goes for this one too.
