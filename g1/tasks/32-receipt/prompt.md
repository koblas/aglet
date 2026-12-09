# Receipt

Print a till receipt on the console. Every amount of money is a whole number of cents and is
never negative; names and labels are ASCII.

- `money(cents)` writes an amount as units, a `.` and two digits of cents: 1205 is `"12.05"`, 5
  is `"0.05"`.
- `line(label, amount, width, fill)` is one line of the receipt: `label`, then `fill` (a
  one-character string) repeated, then `money(amount)`, with as many copies of `fill` as make
  the line `width` characters long. There is always at least one copy, so a line whose label and
  amount do not fit in `width` comes out longer than `width`.
- `print_receipt(console, items, width, discount_percent, tax_percent, itemized)` prints the
  receipt for `items`, each a name and a price, and returns the total. It prints these lines, in
  this order, each with one `print`:
  1. when `itemized` is true, one line per item, in order: its name and price, filled with `"."`;
  2. when `itemized` is true, the label `subtotal` with the subtotal, the sum of the prices;
  3. when `discount_percent` is more than 0, the label `discount` with the discount, which is
     `subtotal * discount_percent / 100`, rounded down;
  4. when `tax_percent` is more than 0, the label `tax` with the tax, which is
     `(subtotal - discount) * tax_percent / 100`, rounded down;
  5. a rule of `width` copies of `"="`;
  6. the label `total` with the total, `subtotal - discount + tax`.

  Every line but an item's is filled with spaces, and every line is made for `width`. Neither
  percentage is negative, and the discount is at most 100.

Example: coffee at 350, a bagel at 275 and juice at 1005, with `width` 20, a 10 percent discount
and 8 percent tax, itemized, print as follows, and the total returned is 1584.

```text
coffee..........3.50
bagel...........2.75
juice..........10.05
subtotal       16.30
discount        1.63
tax             1.17
====================
total          15.84
```

## AGL

A failed `print` stops the work at once and its error is returned.

```agl
fn money(cents: Int) -> String

fn line(label: String; amount: Int, width: Int, fill: String) -> String

fn print_receipt(console: Console, items: List<(String, Int)>; width: Int, discount_percent: Int, tax_percent: Int, itemized: Bool)
  -> Result<Int, Cancelled>
```

## Go

The `Console` interface is in the given `world.go`. A failed `Print` stops the work at once and
its error is returned.

```go
type Item struct {
	Name  string
	Price int
}

func Money(cents int) string

func Line(label string, amount int, width int, fill string) string

func PrintReceipt(console Console, items []Item, width int, discountPercent int, taxPercent int, itemized bool) (int, error)
```
