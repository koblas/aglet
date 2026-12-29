# A rate is shown ten times too low

A customer asked how their usage was priced. `explain` says `flat 3 x 1 = 30.00`, though the catalog
has a rate of 10. The amount is right.

The directory `failing/` shows it: an input like those of `sample/`, with a `commands.txt` and what
SPEC.md asks for in `expected/`. The program gives something else today. Find the cause and fix it,
for every input it touches and not just for this one. What the program does otherwise must not change.
