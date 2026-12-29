# A reused id goes unnoticed

A customer's exporter gave the same id to two different measurements. We expected the program to
refuse the input. It ran, called the second one a repeat and left it out of the bill.

The directory `failing/` shows it: an input like those of `sample/`, with a `commands.txt` and what
SPEC.md asks for in `expected/`. The program gives something else today. Find the cause and fix it,
for every input it touches and not just for this one. What the program does otherwise must not change.
