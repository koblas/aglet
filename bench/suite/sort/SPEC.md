# sort: sort a list of integers

Fill a list with N generated integers, sort it, and reduce the sorted list. Seed 42.

## Phase 1: input

A list of N integers. Each is the next value of `next()` (not `r`), in order.

## Phase 2: sort

Sort the values in ascending order into a second list; the list of phase 1 is left as it was. Use
the language's standard library sort, and write one only if there is none. The sort must be a general
one: no sort made for the range or the distribution of these values.

## Phase 3: checksum

`M = 1000003`, which takes the place of `P` in this benchmark. `sum` starts at 0. For each index `i`
from 0 to N-1, with `v` the value at index `i` of the sorted list:

    sum = (sum + (v mod M) * (i mod M)) mod M

The three phases are separate: the whole input list exists before the sort starts, and the whole
sorted list before the checksum starts.

## Output

    <sum>

Bounds: the intermediate sum stays below 2^40.

## Checks

The first three values are 1250496027, 1116302264 and 1000676753.

N = 3:

    283467

Small N = 1000:

    25308

Full N = 9500000.
