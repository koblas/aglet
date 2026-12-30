# Choose how amounts are rounded

Some customers' books round a half to the even cent.

There is a new option `--rounding <mode>` that goes with every command. Its value is `up`, the
default, or `even`.

- `up` rounds as the program does now: to the nearest cent, halves up.
- `even` rounds to the nearest cent, and a half to the cent that is even: 0.5 cents give 0, 1.5 and
  2.5 cents give 2.
- It holds wherever an amount is rounded: fees, the price models, minimums, percent coupons and tax.
  An allowance is cut down, not rounded, and stays as it is.
- A value that is missing or is neither gives `--rounding needs up or even`. That is checked after
  the value of `--format`. It takes the next argument as its value, whatever it is, and of an option
  given twice the last counts, as with `--jobs`.

The mode must be passed to the code that rounds. Do not keep it in a global or mutable static.
