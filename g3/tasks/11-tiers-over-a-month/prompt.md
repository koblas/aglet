# Tiers fill up over the whole month

When a subscription changes in the middle of a month, both parts of the month can have a usage line
for the same charge. Today each line starts again in the first, dearest tier.

A `graduated` charge now fills its tiers over the month. The units an account was billed for the same
charge (the same plan and meter) in earlier lines of the same invoice have already taken their place
in the tiers, and the units of this line go on from there.

- Lines are taken in the order of the invoice. Units count by their billable quantity.
- The amount of a line is still the sum of `units * rate` over the tiers its own units fall in,
  rounded once.
- In `explain`, when earlier lines took `n` units and `n` is not 0, a line `before <n>` stands between
  `billable <billable>` and the steps of the model. Those steps are as before: a tier shows the units of
  this line that fall in it, and tiers that take none of them are left out.
- A line with a billable quantity of 0 costs nothing, and shows `before <n>` by the same rule.
- The other price models, other charges and other months are not touched.
