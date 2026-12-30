# A cap on a coupon

A percentage of a large invoice can be more than we meant to give away.

A `coupon` gets an optional field `cap`, a `money` of at least 0.01, the last of its fields:
the most the coupon takes from one invoice. Without it there is no limit. It goes with both kinds of coupon.

- The discount is worked out as before and then cut to the cap. What the cap keeps back is still
  there for the coupons that come after.
- When the cap cut the discount of an invoice, its row there ends in `, capped`:
  `coupon spring, capped`. A discount that comes to exactly the cap by itself is not cut.
- A cap below 0.01 is a bad value like any other.

Every other command takes the smaller discount into account and looks as it did.
