KIND = "add a field"

EDITS = [
    ('("agg", t_enum("sum", "max", "last"), OPT)]', '("agg", t_enum("sum", "max", "last"), OPT), ("step", t_count(1), OPT)]'),
    ('            r.setdefault("agg", "sum")\n', '            r.setdefault("agg", "sum")\n            r.setdefault("step", 1)\n'),
    ('            amt, psteps = price(ch, bill)\n', '            raw = bill\n            bill = -(-raw // meter["step"]) * meter["step"]\n            amt, psteps = price(ch, bill)\n'),
    ('            steps.append(f"billable {bill}")\n', '            steps.append(f"billable {raw}")\n            if meter["step"] != 1:\n                steps.append(f"step {meter[\'step\']} = {bill}")\n'),
]

FAULTS = [
    ("the quantity is rounded before the allowance", 'bill = -(-raw // meter["step"]) * meter["step"]', 'bill = max(0, -(-q // meter["step"]) * meter["step"] - allow)'),
    ("rounds down", '-(-raw // meter["step"]) * meter["step"]', 'raw // meter["step"] * meter["step"]'),
    ("always adds a step", '-(-raw // meter["step"]) * meter["step"]', '(raw // meter["step"] + 1) * meter["step"] if meter["step"] > 1 else raw'),
    ("explain shows the rounded quantity as billable", 'f"billable {raw}"', 'f"billable {bill}"'),
    ("the step line is left out when nothing is rounded", 'if meter["step"] != 1:', 'if raw != bill:'),
    ("the report adds up the quantity before rounding", 'qty=q, billable=bill', 'qty=q, billable=raw'),
    ("a step of 0 is allowed", '("step", t_count(1), OPT)', '("step", t_count(0), OPT)'),
]
