# Line numbers

Write `number_lines`, which reads the console's input to its end and prints every line that is
not blank, prefixed with its line number.

- Lines are numbered from 1 in the order they are read. Every line read counts toward the
  numbering, blank or not.
- A line is blank when it is empty or holds only spaces. A blank line is not printed.
- Each printed line is the number, a colon, a space, then the line exactly as it was read
  (leading and trailing spaces kept): line 3 holding `  x` prints `3:   x`.
- Return how many lines were printed. Input with no lines prints nothing and returns 0.
- A failure to read or print stops the work and is returned as the error.

Example: the input lines `alpha`, (empty), `  `, `beta` print `1: alpha` and `4: beta`, and the
result is 2.

The console is handed to the function.

## AGL

```agl
import std.stream

fn number_lines(console: Console) -> Result<Int, stream.Error | Cancelled>
```

## Go

The `Console` interface is in the given `world.go`: `ReadLine` returns the next line without
its line ending, and `false` once the input is over.

```go
func NumberLines(console Console) (int, error)
```
