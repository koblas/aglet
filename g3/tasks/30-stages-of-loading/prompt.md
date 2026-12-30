# A module for each stage of checks

The input is checked in three stages. The second and the third are spread over `load` and the modules
of the records, so nobody can say in one place what a stage finds.

- A module `references` finds all problems of stage 2: duplicate keys, ids of usage that are reused,
  and names of things that no line defines.
- A module `sequence` finds all problems of stage 3, in each account's events in their order.
- `load` reads the files, runs the stages one after the other and puts the result together. It uses
  both modules. They do not use `load`, `source` or each other.

What the program does must not change by one byte: everything in `sample/` still holds. The tests of
the modules you change move with the code they test. Names are written as the language writes them:
only case and underscores may differ. A new module stands beside the others, not inside one of them.
Where SPEC.md's table of modules says otherwise, this task counts.
