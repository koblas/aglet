KIND = "fix a bug"

FAULTS = [
    ('the planted bug: the meter is not compared', 'vals = (r["account"], r["meter"], r["on"], r["qty"])', 'vals = (r["account"], r["on"], r["qty"])'),
    ('the quantity is not compared', 'vals = (r["account"], r["meter"], r["on"], r["qty"])', 'vals = (r["account"], r["meter"], r["on"])'),
    ('the account is not compared', 'vals = (r["account"], r["meter"], r["on"], r["qty"])', 'vals = (r["meter"], r["on"], r["qty"])'),
    ('the day is not compared', 'vals = (r["account"], r["meter"], r["on"], r["qty"])', 'vals = (r["account"], r["meter"], r["qty"])'),
    ('every second use of an id is a problem', 'if first_use[r["id"]] != vals:', 'if True:'),
    ('only the next record is compared', '            else:\n                first_use[r["id"]] = vals\n', '            else:\n                first_use = {r["id"]: vals}\n'),
]
