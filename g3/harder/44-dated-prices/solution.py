KIND = "several linked changes"

EDITS = [
    ('("minimum", t_money, OPT)],', '("minimum", t_money, OPT), ("hold", t_count(0, 3650), OPT)],\n    "price": [("plan", t_id, REQ), ("from", parse_date, REQ), ("fee", t_money, OPT), ("minimum", t_money, OPT)],'),
    ('("model", t_enum(*MODELS), REQ)],', '("model", t_enum(*MODELS), REQ), ("from", parse_date, OPT)],'),
    ('            return ("bad", "missing field: plan")\n', '            return ("bad", "missing field: plan")\n        if kind == "price" and name == "fee" and "fee" not in given and "minimum" not in given:\n            return ("bad", "missing field: fee")\n'),
    ('''            return f'{r["plan"]}/{r["meter"]}'\n''', '''            return f'{r["plan"]}/{r["meter"]}' + (f'/{r["from"]}' if "from" in r else "")\n        if kind == "price":\n            return f'{r["plan"]}/{r["from"]}'\n'''),
    ('if kind in ("meter", "plan", "charge",', 'if kind in ("meter", "plan", "price", "charge",'),
    ("    D.charges = []\n", "    D.charges = []\n    D.prices = []\n"),
    ('            r.setdefault("minimum", 0)\n', '            r.setdefault("minimum", 0)\n            r.setdefault("hold", 0)\n'),
    ('        elif kind == "charge":\n            r.setdefault', '        elif kind == "price":\n            D.prices.append(r)\n        elif kind == "charge":\n            r.setdefault'),
    ("def segments(D, a):\n", '''def in_force(D, plan, day):
    """The lines that a plan's fee, minimum and charges come from on a day."""
    lines = []
    for name in ("fee", "minimum"):
        found = [r for r in D.prices if r["plan"] == plan and name in r and r["from"] <= day]
        lines.append(max(found, key=lambda r: r["from"]) if found else D.plans[plan])
    charges = {}
    for ch in D.charges:
        if ch["plan"] == plan and ch.get("from", date.min) <= day:
            was = charges.get(ch["meter"])
            if was is None or ch.get("from", date.min) > was.get("from", date.min):
                charges[ch["meter"]] = ch
    return lines[0], lines[1], [ch for ch in D.charges if any(ch is x for x in charges.values())]

def segments(D, a):
    out = []
    one = timedelta(days=1)
    for s in plan_segments(D, a):
        until = s["taken"] + D.plans[s["plan"]]["hold"] * one
        def at(day):
            return in_force(D, s["plan"], s["taken"] if day < until else day)
        def ids(day):
            fee, least, charges = at(day)
            return id(fee), id(least), [id(c) for c in charges]
        days = {until} | {r["from"] for r in D.prices + D.charges if r["plan"] == s["plan"] and "from" in r}
        cuts = [x for x in sorted(days) if s["start"] < x and (s["end"] is None or x < s["end"]) and ids(x) != ids(x - one)]
        for start, end in zip([s["start"]] + cuts, cuts + [s["end"]]):
            fee, least, charges = at(start)
            out.append(dict(s, start=start, end=end, fee=fee["fee"], minimum=least["minimum"], charges=charges))
    return out

def plan_segments(D, a):
'''),
    ('cur = dict(start=e["on"], plan=e["plan"],', 'cur = dict(start=e["on"], taken=e["on"], plan=e["plan"],'),
    ('            cur = dict(cur, start=e["on"], plan=', '            if e.get("plan", cur["plan"]) != cur["plan"]:\n                cur = dict(cur, taken=e["on"])\n            cur = dict(cur, start=e["on"], plan='),
    ('rnd(plan["fee"] * s["seats"] * c, Dd)', 'rnd(s["fee"] * s["seats"] * c, Dd)'),
    ("fee {money(plan['fee'])} x", "fee {money(s['fee'])} x"),
    ('        for ch in D.charges:\n            if ch["plan"] != s["plan"]:\n                continue\n', '        for ch in s["charges"]:\n'),
    ('m = rnd(plan["minimum"] * c, Dd)', 'm = rnd(s["minimum"] * c, Dd)'),
    ("minimum {money(plan['minimum'])} x", "minimum {money(s['minimum'])} x"),
    ('return not any(ch["plan"] == s["plan"] and ch["meter"] == r["meter"] for ch in D.charges)', 'return not any(ch["meter"] == r["meter"] for ch in s["charges"])'),
]

FAULTS = [
    ("a price is in force from the day after", 'name in r and r["from"] <= day]', 'name in r and r["from"] < day]'),
    ("the last line of the file counts, not the latest", 'max(found, key=lambda r: r["from"])', "found[-1]"),
    ("the latest line hides an earlier one with the other field", 'r["plan"] == plan and name in r and', 'r["plan"] == plan and r["from"] == max([x["from"] for x in D.prices if x["plan"] == plan and x["from"] <= day], default=None) and name in r and'),
    ("nothing is held", 's["taken"] if day < until else day', "day"),
    ("the hold is a day too long", "day < until else", "day <= until else"),
    ("the hold never ends", 's["taken"] if day < until else day', 's["taken"] if s["taken"] != until else day'),
    ("a change of seats starts the hold again", 'if e.get("plan", cur["plan"]) != cur["plan"]:', "if True:"),
    ("a change of plan keeps the old hold", '                cur = dict(cur, taken=e["on"])\n', "                pass\n"),
    ("a change to the same plan starts the hold again", 'if e.get("plan", cur["plan"]) != cur["plan"]:', 'if "plan" in e:'),
    ("a cut needs another value", "return id(fee), id(least), [id(c) for c in charges]", 'return fee["fee"], least["minimum"], [id(c) for c in charges]'),
    ("a new charge does not cut", "return id(fee), id(least), [id(c) for c in charges]", "return id(fee), id(least)"),
    ("unrated knows no days", 'return not any(ch["meter"] == r["meter"] for ch in s["charges"])', 'return not any(ch["plan"] == s["plan"] and ch["meter"] == r["meter"] for ch in D.charges)'),
    ("the minimum has no dates", 'minimum=least["minimum"]', 'minimum=D.plans[s["plan"]]["minimum"]'),
    ("the key of a dated charge leaves out the day", '''(f'/{r["from"]}' if "from" in r else "")''', '""'),
    ("lines go by the meter's first charge line", "[ch for ch in D.charges if any(ch is x for x in charges.values())]", "list(charges.values())"),
]
