# jsonl: write and read order records as JSON lines

Seed 2024. Three phases, kept separate.

## Phase 1: generate N lines

Hold all N lines in memory as text, one string per record. Record `i` runs from 0 to N-1. For each,
draw in this order:

1. customer number `r(1000)`; `customer` is `c` plus the number padded with zeros to 4 digits
   (`c0061`)
2. status index `r(5)` into `paid`, `pending`, `shipped`, `cancelled`, `refunded`
3. fragment count `m = r(4)`, then `m` draws of `r(5)`, each an index into the fragment list below.
   `note` is those fragments joined by one space (empty when `m = 0`)
4. item count `k = r(8)`, then for each of the `k` items: sku number `r(100000)`, `qty = r(40)`,
   price draw `r(9900)`. `sku` is `SKU-` plus the number padded with zeros to 5 digits;
   `price_cents` is the price draw plus 100
5. coupon draw `r(6)`: 0 → `"PCT05"`, 1 → `"PCT10"`, 2 → `"PCT25"`, 3 → the field is present with
   value `null`, 4 or 5 → the field is absent

Fragments, as actual characters (index 1 contains two double quotes, index 2 two single
backslashes, index 3 one newline character, U+000A, between `line1` and `line2`):

| Index | Decoded text | As it appears inside the JSON string |
| --- | --- | --- |
| 0 | `plain, text` | `plain, text` |
| 1 | `say "hi"` | `say \"hi\"` |
| 2 | `C:\tmp\new` | `C:\\tmp\\new` |
| 3 | `line1`, newline, `line2` | `line1\nline2` |
| 4 | `{"id":7,"items":[]}` | `{\"id\":7,\"items\":[]}` |

A line is one JSON object with no whitespace outside strings, keys in this order: `id` (the integer
`i`), `customer`, `status`, `note`, `items` (array of objects with keys `sku`, `qty`,
`price_cents`), and `coupon` when present. Escape only `"` as `\"`, `\` as `\\` and newline as
`\n`. No line terminator is stored. You may use a JSON encoder or build the text yourself, but the
bytes must match. The four lines for N = 4:

```
{"id":0,"customer":"c0061","status":"pending","note":"","items":[{"sku":"SKU-00627","qty":22,"price_cents":7236},{"sku":"SKU-49444","qty":0,"price_cents":2045},{"sku":"SKU-84057","qty":19,"price_cents":6956}],"coupon":null}
{"id":1,"customer":"c0614","status":"paid","note":"{\"id\":7,\"items\":[]}","items":[{"sku":"SKU-80526","qty":11,"price_cents":7795},{"sku":"SKU-99939","qty":35,"price_cents":5681},{"sku":"SKU-81097","qty":33,"price_cents":8413}],"coupon":"PCT10"}
{"id":2,"customer":"c0123","status":"cancelled","note":"C:\\tmp\\new line1\nline2","items":[{"sku":"SKU-03094","qty":21,"price_cents":7648},{"sku":"SKU-83638","qty":37,"price_cents":2272},{"sku":"SKU-27027","qty":20,"price_cents":6518},{"sku":"SKU-22064","qty":37,"price_cents":7086},{"sku":"SKU-42139","qty":6,"price_cents":1324},{"sku":"SKU-88216","qty":39,"price_cents":3417},{"sku":"SKU-87937","qty":5,"price_cents":6465}],"coupon":"PCT10"}
{"id":3,"customer":"c0603","status":"paid","note":"C:\\tmp\\new plain, text {\"id\":7,\"items\":[]}","items":[]}
```

## Phase 2: parse

After all lines exist, parse every line back with the language's standard JSON facility into typed
records (a record type with a list of item records and an optional coupon) and keep all N in memory.
Phase 2 reads only the lines, never phase 1's values. If the standard library has no JSON, write a
real parser: general enough for any JSON object of this shape in any key order, whitespace
included. Say in your report which you did. An absent coupon and a `null` coupon mean the same: no
coupon.

## Phase 3: validate and aggregate

Visit the parsed records in order. A record is **invalid** if it has no items or if any item has
`qty = 0`. For an invalid record add 1 to `invalid` and do nothing else. For a valid one:

- add 1 to the count of its status
- fold `id` into `ids`
- add the length of the decoded `note` to `note_len`, and the number of `"`, `\` and newline
  characters in the decoded `note` to `note_esc`
- if it has a coupon, add 1 to `coupons`
- if its status is `paid`: `gross` is the sum of `qty * price_cents` over its items; `net =
  floor(gross * (100 - pct) / 100)` where `pct` is 5, 10 or 25 by coupon and 0 without one; add
  `net` to the customer's revenue. The floor is per record.

`customers` is the number of customers with at least one valid paid record. Sort those by revenue
descending, ties by customer string ascending, and take the first 10 (all, if fewer). For each in
that order fold the customer number as an integer (`c0061` → 61), then the revenue, into `top`.

## Output

`bytes` is the total length of the N lines, without terminators.

    jsonl bytes=<bytes> invalid=<invalid> paid=<n> pending=<n> shipped=<n> cancelled=<n> refunded=<n> coupons=<coupons> note_len=<note_len> note_esc=<note_esc> ids=<ids> customers=<customers> top=<top>

Bounds: `net < 2,730,000` per record.

## Checks

N = 4:

    jsonl bytes=1026 invalid=2 paid=1 pending=0 shipped=0 cancelled=1 refunded=0 coupons=2 note_len=41 note_esc=7 ids=33 customers=1 top=525022

Small N = 2000:

    jsonl bytes=528778 invalid=418 paid=297 pending=297 shipped=343 cancelled=328 refunded=317 coupons=824 note_len=29834 note_esc=4358 ids=519912759 customers=247 top=118769149

Full N = 500000.
