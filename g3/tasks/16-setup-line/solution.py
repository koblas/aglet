KIND = "add a case to a sum type"

EDITS = [
    ('("minimum", t_money, OPT)],', '("minimum", t_money, OPT), ("setup", t_money, OPT)],'),
    ('            r.setdefault("minimum", 0)\n', '            r.setdefault("minimum", 0)\n            r.setdefault("setup", 0)\n'),
    ("    lines = []\n    for s in segs:", """    lines = []
    for e in D.events.get(a, []):
        if e["kind"] == "subscribe" and pof(e["on"]) == p and D.plans[e["plan"]]["setup"] > 0:
            plan = D.plans[e["plan"]]
            lines.append(dict(kind="setup", plan=e["plan"], amount=plan["setup"], text=f"{plan['name']}: setup",
                              steps=[f"setup {e['on']} = {money(plan['setup'])}"]))
    for s in segs:"""),
    ('{"all": ("fee", "usage", "minimum", "extra"), "fees": ("fee",),', '{"all": ("setup", "fee", "usage", "minimum", "extra"), "fees": ("setup", "fee"),'),
    ('("credit", "revenue-usage", s(("usage", "minimum"))),', '("credit", "revenue-setup", s(("setup",))),\n             ("credit", "revenue-usage", s(("usage", "minimum"))),'),
    ("""key = {"fee": (0, f"fee {l['plan']}"),""", """key = {"fee": (0, f"fee {l['plan']}"), "setup": (0.5, f"setup {l['plan']}"),"""),
    ("dict(acc=set(), fee=0, usage=0, extra=0)", "dict(acc=set(), fee=0, setup=0, usage=0, extra=0)"),
    ('r[{"fee": "fee",', 'r[{"fee": "fee", "setup": "setup",'),
    ('N(money(r["fee"])), N(money(r["usage"])),', 'N(money(r["fee"])), N(money(r["setup"])), N(money(r["usage"])),'),
    ('N(money(r["fee"] + r["usage"] + r["extra"]))', 'N(money(r["fee"] + r["setup"] + r["usage"] + r["extra"]))'),
    ('tf, tu, te = (sum(r[x] for r in agg.values()) for x in ("fee", "usage", "extra"))', 'tf, ts, tu, te = (sum(r[x] for r in agg.values()) for x in ("fee", "setup", "usage", "extra"))'),
    ("N(money(tf)), N(money(tu)), N(money(te)), N(money(tf + tu + te))", "N(money(tf)), N(money(ts)), N(money(tu)), N(money(te)), N(money(tf + ts + tu + te))"),
    ('["plan", "accounts", "fees", "usage", "extra", "total"], rows, [False] + [True] * 5, total)', '["plan", "accounts", "fees", "setup", "usage", "extra", "total"], rows, [False] + [True] * 6, total)'),
]

FAULTS = [
    ("the seats multiply it", 'amount=plan["setup"], text', 'amount=plan["setup"] * e.get("seats", 1), text'),
    ("a change of plan costs it too", 'if e["kind"] == "subscribe" and pof(e["on"]) == p and D', 'if e["kind"] in ("subscribe", "change") and "plan" in e and pof(e["on"]) == p and D'),
    ("a line of 0 is shown", 'and D.plans[e["plan"]]["setup"] > 0:', ':'),
    ("coupons for fees leave it out", '"fees": ("setup", "fee"),', '"fees": ("fee",),'),
    ("coupons for all leave it out", '"all": ("setup", "fee",', '"all": ("fee",'),
    ("the journal books it as fees", '("credit", "revenue-fees", s(("fee",))), ("credit", "revenue-setup", s(("setup",))),', '("credit", "revenue-fees", s(("fee", "setup"))),'),
    ("compare shows it before the fees", '"setup": (0.5,', '"setup": (-1,'),
    ("the revenue total leaves it out", 'r["fee"] + r["setup"] + r["usage"]', 'r["fee"] + r["usage"]'),
    ("only the first subscription costs it", "    for s in segs:\n        start", "    lines = lines[:1]\n    for s in segs:\n        start"),
    ("it stands after the lines of the parts", '    for e in D.events.get(a, []):\n        if e["kind"] == "extra"', '    lines.sort(key=lambda x: x["kind"] == "setup")\n    for e in D.events.get(a, []):\n        if e["kind"] == "extra"'),
    ("a filter on plan leaves it out", 'plans = {l["plan"] for l in inv["lines"] if l["plan"]}', 'plans = {l["plan"] for l in inv["lines"] if l["plan"] and l["kind"] != "setup"}'),
    ("it does not count its account for the plan", 'r["acc"].add(inv["account"])', 'l["kind"] == "setup" or r["acc"].add(inv["account"])'),
]
