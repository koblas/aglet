KIND = "add a field"

EDITS = [
    ('("exempt", t_flag, OPT), ("terms", t_count(0, 365), OPT)]', '("exempt", t_flag, OPT), ("terms", t_count(0, 365), OPT), ("grace", t_count(0, 90), OPT)]'),
    ('            r.setdefault("terms", 30)\n', '            r.setdefault("terms", 30)\n            r.setdefault("grace", 0)\n'),
    ('    stage = "ok" if late <= 0 else "reminder" if late <= 14 else "warning" if late <= 45 else "suspend"', '    over = late - D.accounts[a]["grace"]\n    stage = "ok" if over <= 0 else "reminder" if over <= 14 else "warning" if over <= 45 else "suspend"'),
    ('[N(money(x)) for x in b] + [T(stage)]', '[N(money(x)) for x in b] + [N(D.accounts[a2]["grace"]), T(stage)]'),
    ('[N(money(x)) for x in tot] + [None]', '[N(money(x)) for x in tot] + [None, None]'),
    ('"prepaid", "stage"]', '"prepaid", "grace", "stage"]'),
    ('[False] + [True] * 6 + [False], total)', '[False] + [True] * 7 + [False], total)'),
    ('S + timedelta(days=14)', 'S + timedelta(days=14 + acc["grace"])'),
    ('S + timedelta(days=7)', 'S + timedelta(days=7 + acc["grace"])'),
]

FAULTS = [
    ("the buckets go by grace too", 'rows.append((inv, inv["due"] - pay, (S - inv["payable"]).days))', 'rows.append((inv, inv["due"] - pay, (S - inv["payable"]).days - D.accounts[a]["grace"]))'),
    ("grace ends a day early", '"ok" if over <= 0 else', '"ok" if over < 0 else'),
    ("only the first stage waits", '"warning" if over <= 45', '"warning" if late <= 45'),
    ("the warning's date is not moved", 'S + timedelta(days=14 + acc["grace"])', 'S + timedelta(days=14)'),
    ("the suspension's date is not moved", 'S + timedelta(days=7 + acc["grace"])', 'S + timedelta(days=7)'),
    ("the letter tells the days less grace", 'nd = "1 day" if most == 1 else f"{most} days"', 'most -= acc["grace"]\n            nd = "1 day" if most == 1 else f"{most} days"'),
    ("the total row adds up grace", 'for x in tot] + [None, None]', 'for x in tot] + [N(sum(D.accounts[x]["grace"] for x in by)), None]'),
    ("the letter leaves out what is inside the grace", 'if o > 0 and dl > 0]', 'if o > 0 and dl > D.accounts[a2]["grace"]]'),
]
