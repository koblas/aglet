# Rules shared by the specified benchmarks

Fourteen benchmarks have a `SPEC.md` beside them: `dijkstra`, `exprs`, `file-io`, `inventory`,
`jsonl`, `lru`, `net-pong`, `par-map`, `pipeline`, `select-fan-in`, `sort`, `strings`, `tasks` and
`word-count`. A new version of one, in any language, is written from that spec and these rules alone,
so all versions do the same work. The Go program of each satisfies its spec.

Where a spec says something else than these rules, the spec holds. `net-pong` is a server: it takes a
port instead of a size and prints nothing, and its spec says which rules it leaves out.

## Program contract

- One program per benchmark. The first command-line argument is an integer `N >= 1`.
- It prints exactly one line to stdout, ended by one newline: the line the spec's "Output" section
  defines. Fields are separated by one space, integers are plain decimal with no separators or
  padding. Exit code 0.
- Standard library only. No clock, no host randomness, no input files, no network. Two exceptions:
  `file-io` writes a file of its own and reads it back, and `net-pong` serves TCP on this machine.
- The result must not depend on hash-map iteration order, locale or thread scheduling.
- Do the work the spec describes. Do not replace a phase with a closed form, fuse phases the spec
  says are separate, or hard-code results.
- Write it as you would write good production code in the language: idiomatic, typed, readable.
  Then make it reasonably fast; do not contort it.

## Random numbers

All inputs come from one linear congruential generator per program. The state `x` starts at the
seed the spec states.

    next():  x = (x * 1103515245 + 12345) mod 2147483648 ; return x
    r(k):    v = next() ; return floor(v * k / 2147483648)      -- an integer in 0 .. k-1

- The first draw advances the state before it returns, so the seed itself is never returned.
- Every `r(k)` is exactly one `next()`. Draws happen in the order the spec lists them, one at a
  time. Beware of languages that do not fix the evaluation order of arguments or fields: bind each
  draw to a name first.
- `r(k)` uses the high bits. `next() mod k` is wrong.
- Check: seed 42 gives `next()` = 1250496027, 1116302264, 1000676753, and `r(100)` from the same
  start gives 58, 51, 46.
- `file-io`, `sort`, `strings`, `tasks` and `word-count` do not use `r(k)`. They take `next()` as it
  is, or a draw that their spec defines.

## Arithmetic

- Integers only, no floating point is needed. `P = 1000000007`, except in `sort`, which has a
  modulus of its own.
- Every value and every intermediate in the specs is non-negative and fits in a signed 64-bit
  integer. `floor` and `mod` are therefore ordinary integer division and remainder.
- The product inside `next()` reaches about 2^61, above 2^53, so a language whose default number is
  a double needs care there. In `r(k)`, `k <= 2^22`, so `v * k < 2^53`.
- "Fold `v` into `h`" means `h = (h * 31 + v) mod P`. Every hash starts at 0. The intermediate
  `h * 31 + v` is below 2^53 in every benchmark.

## Text

ASCII only, so byte length, character count and code-point count are the same.
