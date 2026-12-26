# par-map: a pure function over a large list, on every core

Build a list, map a CPU-bound pure function over it in parallel, then reduce the results in order.
Seed 7.

## Phase 1: input

A list of N integers. Each is `r(1000000) + 1`, in order.

## Phase 2: the parallel map

Compute `f(s)` for every element, giving a list of N results in the order of the input.

The Collatz walk from `n >= 1`: while `n` is not 1, replace `n` by `n / 2` when it is even and by
`3n + 1` when it is odd. Its length is the number of replacements, and its peak is the largest value
reached, the start included. The walk from 1 has length 0 and peak 1.

`f(s)` walks from each of the 64 starts `s, s + 1, .., s + 63` and returns two integers:

- `steps`: the sum of the 64 lengths;
- `peak`: the largest of the 64 peaks.

`f` is pure. Do not cache walks, within a call or between calls.

## Phase 3: the reduction

One pass over the results, in input order, on one task. All totals start at 0. For each result:
`total += steps`, `peak = max(peak, the result's own peak)`, then fold `steps` into `hash`, then fold
the result's own peak, mod P, into `hash`.

## Concurrency requirements

- Phase 2 must be able to use every core. Use the language's parallel map when its standard library
  has one. Otherwise split the list over as many workers as there are cores.
- The cost of `f` differs between elements, so a split should not leave cores idle for long.
- The three phases are separate: the whole input list exists before phase 2 starts, and the whole
  result list before phase 3 starts.

## Output

    par-map items=<N> steps=<total> peak=<peak> hash=<hash>

Bounds: no walk in this range passes 2^53, and `total` stays below 2^53 for N up to 10^9.

## Checks

The first three elements are 597057, 299265 and 331675. `f(1)` is steps 1696, peak 9232; `f(27)` is
steps 2325, peak 9232; `f(999937)` is steps 10492, peak 69275140.

N = 3:

    par-map items=3 steps=26457 peak=55151764 hash=449080709

Small N = 1000:

    par-map items=1000 steps=8419303 peak=24648077896 hash=525274365

Full N = 200000.
