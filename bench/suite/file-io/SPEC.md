# file-io: write a file line by line and read it back

Write N generated numbers to a file, one to a line, read the file back line by line, and remove it.
Seed 42.

## The file

`bench-file-io.tmp` in the working directory. If it exists already, its old content is discarded.

## Phase 1: write

For each of N values of `next()` (not `r`), in order, write one line: the number in plain decimal
and one newline character. Every line is written on its own as it is generated. Writes may be
buffered. When phase 1 ends, everything has reached the file and the file is closed.

## Phase 2: read

Open the file again and read it one line at a time to its end. Phase 2 uses only what it reads, never
the values of phase 1. For each line:

- `lines += 1`
- `bytes +=` the length of the line, its newline included
- parse the line as an integer and fold it into `hash`

Reads may be buffered. Close the file, then remove it.

Neither phase holds the whole file or all its lines in memory: memory does not grow with N.

## Errors

An error from creating, writing, reading, closing or removing the file ends the program with a
message on stderr and a non-zero exit code. None is ignored where the language reports it.

## Output

After the file is removed:

    <lines> <bytes> <hash>

## Checks

The first three lines are `1250496027`, `1116302264` and `1000676753`.

N = 3:

    3 33 332720225

Small N = 1000:

    1000 10497 59915380

Full N = 8000000, a file of 84 MB.
