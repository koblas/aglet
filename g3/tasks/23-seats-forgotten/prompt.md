# Seats are lost with a change of plan

A customer with 5 seats moved to a larger plan in the middle of the month. Since that day we bill them
for one seat.

The directory `failing/` shows it: an input like those of `sample/`, with a `commands.txt` and what
SPEC.md asks for in `expected/`. The program gives something else today. Find the cause and fix it,
for every input it touches and not just for this one. What the program does otherwise must not change.
