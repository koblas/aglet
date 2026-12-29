# strings: build, split, upper-case and join text

Build one long text from N generated words, take it apart again, upper-case every word, and put it
back together. Seed 42.

## Phase 1: build the text

The vocabulary, by index from 0:

    alpha bravo charlie delta echo foxtrot golf hotel
    india juliet kilo lima mike november oscar papa

Each of the N words is the vocabulary entry with index `floor(next() / 65536) mod 16` (one `next()`
per word; not `r`). A line is 8 consecutive words joined by one space; the last line holds what is
left, 1 to 8 words. The text is all lines joined by one newline character (U+000A), with none after
the last line. Phase 1 ends with the whole text in memory as one string.

## Phase 2: transform it

Phase 2 reads only the text, never the words or lines of phase 1. Split the text into lines at the
newlines, and each line into words at the spaces. Upper-case each word on its own. Join the words of
a line by one space, and all lines by one newline, none after the last. Phase 2 ends with the whole
result in memory as one string.

## Phase 3: hash the result

Go through the result character by character, newlines and spaces included, and fold each
character's Unicode code point into `hash`. `length` is the number of characters in the result.

The text is ASCII, but the program does not rely on that: it splits, upper-cases, counts and walks
the text in a way that would be right for any Unicode text.

## Output

    <length> <hash>

## Checks

The first three words are `juliet`, `juliet` and `foxtrot`.

N = 3:

    21 229745881

Small N = 1234 (its last line has 2 words):

    7538 54852584

Full N = 6000000.
