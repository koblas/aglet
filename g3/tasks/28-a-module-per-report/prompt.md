# A module for each report

`report` works out all five reports. Two people cannot work on two reports without getting in each
other's way.

- There are five modules: `revenue_report`, `usage_report`, `tax_report`, `aging_report` and
  `alert_report`. Each works out one report as a table.
- None of the five uses another of them or `report`. What several need belongs to a module below them.
- `report` keeps the kinds of report and picks the module for a kind. It uses each of the five, and
  works nothing out: it no longer uses `aging`, `alert` or `money`.

What the program does must not change by one byte: everything in `sample/` still holds. The tests of
the modules you change move with the code they test. Names are written as the language writes them:
only case and underscores may differ. A new module stands beside the others, not inside one of them.
Where SPEC.md's table of modules says otherwise, this task counts.
