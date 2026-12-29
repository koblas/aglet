# Warn about input that looks wrong

Some input is allowed and still is likely a slip. `check` should say so.

Input without problems can have warnings:

| Message | At the line of | When |
| --- | --- | --- |
| `plan never taken: <id>` | the plan | No `subscribe` or `change` names it |
| `coupon never redeemed: <id>` | the coupon | No `redeem` names it |
| `no tax for region <region>` | the account | The account is not exempt and no `tax` is there for its region |

`check` prints a line `warnings <count>` after its counts, always. After it comes a line
`<file>:<line>: warning: <message>` for each warning, those of `catalog.txt` first, and by line
within a file. A warning does not change the exit status, and no other command prints any.

When the input has problems, only the problems are printed, as before.

The warnings are found where the input is loaded and are part of what loading gives back, beside the
data and the counts.
