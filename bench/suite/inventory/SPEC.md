# inventory: a stock ledger with typed errors

Seed 31337. A ledger for `S = 1000` SKUs, numbered `0 .. 999`. Each SKU has `on_hand` (starts at 20)
and `reserved` (starts at 0). A **hold** is an open reservation: an id, a SKU, a quantity and an
`expires` tick. Hold ids are 0, 1, 2, ... in order of creation; only a successful Reserve uses one.
`next_id` is the id the next hold will get.

Model commands, successes and errors as typed values: a command type with a payload per kind, and an
operation that returns either a success or an error value. Do not use exceptions or panics for the
error kinds, unless that is the language's normal way to signal expected errors.

## Commands

N commands. Command number `t` (0 to N-1) runs at tick `t`; the tick advances whether or not the
command succeeds. Draw `c = r(100)`, then by `c`:

| `c` | Command | Further draws, in order |
| --- | --- | --- |
| 0–14 | Restock | `sku = r(1020)`, `qty = r(11)` |
| 15–49 | Reserve | `sku = r(1020)`, `qty = r(11)`, `d = r(3000)`; `ttl = d + 1` |
| 50–64 | Release | `back = r(500)` |
| 65–89 | Ship | `back = r(500)` |
| 90–99 | Audit | `sku = r(1020)` |

All draws happen before the command is applied, also when it will fail. Release and Ship name the
hold with id `next_id - 1 - back`, using `next_id` at that moment; the id can be negative, and then
no such hold exists.

## Rules

Checks run in the order listed; the first that fails gives the error. A failed command changes
nothing, except HoldExpired as stated.

**Restock**: `sku >= 1000` → UnknownSku. `qty = 0` → InvalidQuantity. Else `on_hand += qty`;
success Restocked.

**Reserve**: `sku >= 1000` → UnknownSku. `qty = 0` → InvalidQuantity. `on_hand - reserved < qty` →
InsufficientStock. Else create a hold with `expires = t + ttl` and `reserved += qty`; success
Reserved.

**Release**: no open hold with that id (never created, or already closed) → UnknownHold. If
`t > expires` → close the hold and return HoldExpired. Else close the hold; success Released.

**Ship**: the same two checks as Release. Else close the hold and `on_hand -= ` its quantity;
success Shipped.

**Audit**: `sku >= 1000` → UnknownSku. Else close every open hold of that SKU with `t > expires`;
success Audited. Closing none is still a success.

**Closing** a hold removes it and subtracts its quantity from the SKU's `reserved`. Holds expire only
when a command finds them expired as above; until then an expired hold is still open and its
quantity still reserved.

## Complexity

O(1) expected per command, except Audit: proportional to the open holds of that one SKU, not to all
holds. O(log n) maps are acceptable if they are what the language offers. Closed holds must not
keep using memory: O(S + open holds). A map that keeps its peak capacity after removals is fine.

## Outcomes and hash

After each command fold its outcome's code, then its detail, into `hash`:

| Code | Outcome | Output field | Detail |
| --- | --- | --- | --- |
| 1 | Restocked | `restocked` | the SKU's new `on_hand` |
| 2 | Reserved | `reserved` | the new hold id |
| 3 | Released | `released` | the hold's quantity |
| 4 | Shipped | `shipped` | the hold's quantity |
| 5 | Audited | `audited` | how many holds it closed |
| 6 | UnknownSku | `unknown_sku` | the `sku` drawn |
| 7 | InvalidQuantity | `invalid_quantity` | the quantity, 0 |
| 8 | InsufficientStock | `insufficient_stock` | `on_hand - reserved` at the check |
| 9 | UnknownHold | `unknown_hold` | the `back` drawn |
| 10 | HoldExpired | `hold_expired` | the hold id |

## Output

One line, wrapped here only for reading; single spaces between fields. `on_hand` and `held` are the
totals of `on_hand` and `reserved` over all SKUs at the end, `open` the number of open holds (expired
but unclosed ones included), then the count of each outcome.

    inventory on_hand=<n> held=<n> open=<n> restocked=<n> reserved=<n> released=<n> shipped=<n>
    audited=<n> unknown_sku=<n> invalid_quantity=<n> insufficient_stock=<n> unknown_hold=<n>
    hold_expired=<n> hash=<hash>

## Checks

N = 10:

    inventory on_hand=20015 held=14 open=2 restocked=2 reserved=2 released=0 shipped=0 audited=2 unknown_sku=0 invalid_quantity=0 insufficient_stock=0 unknown_hold=4 hold_expired=0 hash=767944451

Small N = 20000:

    inventory on_hand=24407 held=4407 open=816 restocked=2711 reserved=5708 released=1230 shipped=1983 audited=1942 unknown_sku=232 invalid_quantity=892 insufficient_stock=521 unknown_hold=3858 hold_expired=923 hash=284967248

Full N = 4000000.
