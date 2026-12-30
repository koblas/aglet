# Take render apart

`render` has grown into the place for every text the program prints, so it depends on half of the
program.

- `render` keeps the text of an invoice and of the line above `history`, and nothing more.
- A module `explain` has the text of an explanation.
- A module `summary` has what `check` and `bill` print.
- The text of `journal.txt` belongs to `journal`, and the text of a letter to `reminder`.
- So `render` no longer uses `journal`, `load`, `pricing`, `reminder` or `wrap`, and `explain` and
  `summary` do not use `render`.

What the program does must not change by one byte: everything in `sample/` still holds. The tests of
the modules you change move with the code they test. Names are written as the language writes them:
only case and underscores may differ. A new module stands beside the others, not inside one of them.
Where SPEC.md's table of modules says otherwise, this task counts.
