# A day that nobody pays for

A customer changed to another plan and changed back the next day. The invoice has no line for that
day at all, and their usage of that day is counted as unrated.

The directory `failing/` shows it: an input like those of `sample/`, with a `commands.txt` and what
SPEC.md asks for in `expected/`. The program gives something else today. Find the cause and fix it,
for every input it touches and not just for this one. What the program does otherwise must not change.
