KIND = "change a public signature"

EDITS = [
    ("def price(ch, q):", "def price(ch, q, before=0):"),
    ("top = q if b is None else min(q, b)\n            units = max(0, top - prev)", "top = before + q if b is None else min(before + q, b)\n            units = max(0, top - max(prev, before))"),
    ('                prev = b\n        amt = rnd(total, 10000)\n        return amt, steps', '                prev = b\n        amt = rnd(total, 10000)\n        steps = ([f"before {before}"] if before else []) + steps\n        return amt, steps'),
    ("    lines = []\n    for s in segs:", "    lines = []\n    billed = {}\n    for s in segs:"),
    ("            amt, psteps = price(ch, bill)\n", '            key = (ch["plan"], ch["meter"])\n            amt, psteps = price(ch, bill, billed.get(key, 0))\n            billed[key] = billed.get(key, 0) + bill\n'),
]

FAULTS = [
    ("only the line just before counts", "billed[key] = billed.get(key, 0) + bill", "billed[key] = bill"),
    ("units count by meter, whatever the plan", 'key = (ch["plan"], ch["meter"])', 'key = ch["meter"]'),
    ("units count by quantity, not by billable", "billed.get(key, 0) + bill", "billed.get(key, 0) + q"),
    ("no before line when nothing is billed", "if before else []) + steps", "if before and q else []) + steps"),
    ("the first tier is skipped over once units were billed", "units = max(0, top - max(prev, before))", "units = max(0, top - max(prev, before)) if not before or prev or b is None else 0"),
    ("a line that starts at a bound stays in the lower tier", "units = max(0, top - max(prev, before))", "units = max(0, top - max(prev, before - (before == b)))"),
    ("the before line stands before billable", "            steps += psteps\n", "            steps += psteps\n            if psteps[0].startswith('before'):\n                steps.remove(psteps[0])\n                steps.insert(-len(psteps), psteps[0])\n"),
]
