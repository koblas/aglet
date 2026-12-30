# Take the standing out of aging

`aging` does two jobs. It works out where an account stands: which invoices its payments have paid,
what is open, how late it is, what is prepaid and which stage that makes. And it sorts what is open
into the buckets of a report. The letters need the first and not the second.

- A module `standing` holds the first job, the stages included. It does not use `aging`.
- `aging` keeps the buckets and gets the rest from `standing`.
- `reminder` uses `standing` and no longer uses `aging`.

What the program does must not change by one byte: everything in `sample/` still holds. The tests of
the modules you change move with the code they test. Names are written as the language writes them:
only case and underscores may differ. A new module stands beside the others, not inside one of them.
Where SPEC.md's table of modules says otherwise, this task counts.
