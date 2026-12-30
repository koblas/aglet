# A coupon takes more than it should

We gave a customer a coupon of 25.00 on the fees of their plan, which costs 10.00 a month. Their
invoice shows a discount of 25.00, so the coupon also paid for part of their usage.

The directory `failing/` shows it: an input like those of `sample/`, with a `commands.txt` and what
SPEC.md asks for in `expected/`. The program gives something else today. Find the cause and fix it,
for every input it touches and not just for this one. What the program does otherwise must not change.
