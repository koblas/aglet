# Retry with backoff

Write `retry`, which runs an operation until it succeeds or a number of attempts is used up,
waiting longer after each failure.

- `op` is called with the attempt number: 1 for the first attempt, 2 for the second, and so on.
  It returns a value on success and an error message on failure.
- Make at most `attempts` attempts (`attempts` is at least 1). Stop at the first success.
- Between a failed attempt and the next one, sleep on the clock: 1 second after the first
  failure, 2 seconds after the second, 4 after the third, doubling each time. Never sleep after
  the last attempt, nor after a success.
- Return the outcome of the last attempt made (the success, or the last failure) together with
  the number of attempts made.
- A failed sleep stops the work at once, and its error is returned instead.

Example: an operation that fails on attempts 1 and 2 and returns 42 on attempt 3, with
`attempts` 5, gives the value 42 after 3 attempts, having slept 1 + 2 = 3 seconds.

The clock is handed to the function. Tests check the result, the number of attempts and the total
time slept on the clock.

## AGL

```agl
type Outcome = { result: Result<Int, String>, attempts: Positive }

fn retry(clock: Clock, op: fn(Positive) -> Result<Int, String>; attempts: Positive) -> Result<Outcome, Cancelled>
```

## Go

The `Clock` interface is in the given `world.go`. `Retry` returns the last attempt's value or
error, the number of attempts, and the clock's error if a sleep failed (then the value and
attempt count do not matter).

```go
func Retry(clock Clock, attempts int, op func(attempt int) (int, error)) (value int, used int, err error)
```
