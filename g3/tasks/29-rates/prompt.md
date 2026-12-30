# Rates are not amounts

`money` holds amounts, rates and percentages. Only the first are money.

- A module `rates` holds rates and percentages: their types, how they are read and how they are
  written, and what a rate or a percentage of something comes to.
- `money` keeps amounts and the rounding of them. It does not use `rates`; `rates` may use `money`.
- Whoever needs a rate or a percentage gets it from `rates`: at least `catalog` and `pricing` do.
  `money` does not hand them on.

What the program does must not change by one byte: everything in `sample/` still holds. The tests of
the modules you change move with the code they test. Names are written as the language writes them:
only case and underscores may differ. A new module stands beside the others, not inside one of them.
Where SPEC.md's table of modules says otherwise, this task counts.
