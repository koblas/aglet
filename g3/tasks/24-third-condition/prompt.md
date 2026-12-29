# A filter refuses a third condition

`region = ON and plan = p and due > 5` is a good filter, but `find` ends with a message that it is bad.
With any two of the three conditions it works.

The directory `failing/` shows it: an input like those of `sample/`, with a `commands.txt` and what
SPEC.md asks for in `expected/`. The program gives something else today. Find the cause and fix it,
for every input it touches and not just for this one. What the program does otherwise must not change.
