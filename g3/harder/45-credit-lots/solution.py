KIND = "several linked changes"

EDITS = [
    ('"credit": EV + [("amount", t_money, REQ), ("note", t_text, OPT)],', '"credit": EV + [("amount", t_money, REQ), ("note", t_text, OPT), ("expires", parse_date, OPT), ("scope", t_enum("all", "fees", "usage"), OPT)],'),
    ("        if v is None:\n            return (\"bad\", f'bad {name}:", "        if v is None or (name == \"expires\" and v <= out[\"on\"]):\n            return (\"bad\", f'bad {name}:"),
    ("    used = 0\n    while p <= upto:", '    lots = [e for e in evs if e["kind"] == "credit"]\n    for e in lots:\n        e["left"] = e["amount"]\n    while p <= upto:'),
    ('''            bal = sum(e["amount"] for e in evs if e["kind"] == "credit" and e["on"] <= last) - used
            credit = min(bal, total)
            used += credit
''', '''            room = {"all": total, "fees": sum(l["amount"] for l in lines if l["kind"] == "fee"),
                    "usage": sum(l["amount"] for l in lines if l["kind"] in ("usage", "minimum"))}
            credit = 0
            for e in sorted(lots, key=lambda e: e.get("expires", date.max)):
                if e["on"] > last or e.get("expires", date.max) <= last:
                    continue
                scope = e.get("scope", "all")
                take = min(e["left"], total - credit, room[scope])
                e["left"] -= take
                room[scope] -= take
                credit += take
'''),
    ('REPORTS = ("revenue", "usage", "tax", "aging", "alerts")', 'REPORTS = ("revenue", "usage", "tax", "aging", "alerts", "credit")'),
    ('''        cur = None
        for n, e in enumerate(D.events.get(a, [])):
''', '''        cur = None
        for n, e in enumerate(D.events.get(a, [])):
            if e["kind"] == "credit" and e.get("expires", date.max) <= S and e["left"] > 0:
                items.append((e["expires"], 0.5, n, ("expired", e, e.get("note"))))
        for n, e in enumerate(D.events.get(a, [])):
'''),
    ('                if k in ("credit", "extra"):', '                if k == "expired":\n                    amt = N(neg(e["left"]))\n                elif k in ("credit", "extra"):'),
    ('''        else:
            rows = []
            for al in''', '''        elif kind == "credit":
            rows, tot = [], [0] * 4
            for a2 in by:
                lots = [e for e in D.events.get(a2, []) if e["kind"] == "credit" and e["on"] < S]
                if not lots:
                    continue
                gone = sum(e["left"] for e in lots if e.get("expires", date.max) <= S)
                left = sum(e["left"] for e in lots) - gone
                granted = sum(e["amount"] for e in lots)
                row = [granted, granted - gone - left, gone, left]
                tot = [x + y for x, y in zip(tot, row)]
                rows.append([T(a2)] + [N(money(x)) for x in row])
            out += emit_table(fmt, ["account", "granted", "used", "expired", "left"], rows, [False] + [True] * 4,
                              [T("total")] + [N(money(x)) for x in tot])
        else:
            rows = []
            for al in'''),
]

FAULTS = [
    ("credits go by their events only", 'sorted(lots, key=lambda e: e.get("expires", date.max))', "lots"),
    ("those with no end come first", 'sorted(lots, key=lambda e: e.get("expires", date.max))', 'sorted(lots, key=lambda e: e.get("expires", date.min))'),
    ("a credit that expires on the month's last day is used", 'e.get("expires", date.max) <= last:', 'e.get("expires", date.max) < last:'),
    ("a credit that expires on the day of issue is not used", 'e.get("expires", date.max) <= last:', 'e.get("expires", date.max) <= pfirst(pnext(p)):'),
    ("each credit has the room of its scope to itself", "                room[scope] -= take\n", '                room["all"] -= take\n'),
    ("a credit for fees pays for anything", "take = min(e[\"left\"], total - credit, room[scope])", "take = min(e[\"left\"], total - credit)"),
    ("minimum lines are no usage", 'l["kind"] in ("usage", "minimum"))}', 'l["kind"] == "usage")}'),
    ("a credit for usage pays for extras", 'l["kind"] in ("usage", "minimum"))}', 'l["kind"] in ("usage", "minimum", "extra"))}'),
    ("a credit used up expires too", ' and e["left"] > 0:\n', ":\n"),
    ("the amount expired is the amount granted", 'amt = N(neg(e["left"]))', 'amt = N(neg(e["amount"]))'),
    ("expired rows come after events", '(e["expires"], 0.5, n,', '(e["expires"], 1.5, n,'),
    ("expired rows come before invoices", '(e["expires"], 0.5, n,', '(e["expires"], -1, n,'),
    ("the report expires a credit a day late", 'gone = sum(e["left"] for e in lots if e.get("expires", date.max) <= S)', 'gone = sum(e["left"] for e in lots if e.get("expires", date.max) < S)'),
    ("the report takes credits of the next month", 'e["kind"] == "credit" and e["on"] < S]', 'e["kind"] == "credit" and e["on"] <= S]'),
    ("expires may be the day of the event", 'v <= out["on"]', 'v < out["on"]'),
]
