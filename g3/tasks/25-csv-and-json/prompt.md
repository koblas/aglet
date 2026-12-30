# A module for each export format

`export` turns a table into CSV and into JSON. The two have nothing in common but the table, and more
formats will come.

- A module `csv` turns a table into CSV, and a module `json` turns one into JSON.
- Neither uses the other. What both need, if anything, belongs to `table`.
- The module `export` is gone, and nothing is left in its place that only passes calls on.

What the program does must not change by one byte: everything in `sample/` still holds. The tests of
the modules you change move with the code they test. Names are written as the language writes them:
only case and underscores may differ. A new module stands beside the others, not inside one of them.
Where SPEC.md's table of modules says otherwise, this task counts.
