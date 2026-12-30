KIND = "several linked changes"

EDITS = [
    ('("on", parse_date, REQ), ("qty", count0, REQ)]}', '("on", parse_date, REQ), ("qty", count0, REQ), ("known", parse_date, OPT)]}'),
    ("        if v is None:\n            return (\"bad\", f'bad {name}:", "        if v is None or (name == \"known\" and v < out[\"on\"]):\n            return (\"bad\", f'bad {name}:"),
    ('vals = (r["account"], r["meter"], r["on"], r["qty"])', 'r.setdefault("known", r["on"])\n            vals = (r["account"], r["meter"], r["on"], r["qty"], r["known"])'),
    ("def month_lines(D, a, segs, p):\n", "def month_lines(D, a, segs, p, upto):\n    known = pfirst(pnext(upto))\n"),
    ('if r["meter"] == ch["meter"] and start', 'if r["known"] < known and r["meter"] == ch["meter"] and start'),
    ("    used = 0\n    while p <= upto:\n        lines = month_lines(D, a, segs, p)\n", '''    used = 0
    billed = {}
    def cost(m, at):
        out = {}
        for l in month_lines(D, a, segs, m, at):
            if l["kind"] in ("usage", "minimum"):
                out[l["plan"]] = out.get(l["plan"], 0) + l["amount"]
        return out
    while p <= upto:
        lines = month_lines(D, a, segs, p, p)
        fixes = []
        # Only a record that became known this month can raise a cost.
        for m in sorted(m for m in billed if any(pof(r["on"]) == m and pof(r["known"]) == p for r in D.usage.get(a, []))):
            for pl, now in sorted(cost(m, p).items(), key=lambda x: x[0].encode()):
                was = billed[m].get(pl, 0)
                if now > was:
                    fixes.append(dict(kind="correction", plan=pl, amount=now - was, text=f"{D.plans[pl]['name']}: correction for {ptext(m)}",
                                      steps=[f"cost {money(now)}", f"billed {money(was)}", f"short {money(now - was)}"]))
                    billed[m][pl] = now
        billed[p] = cost(p, p)
        lines = [l for l in lines if l["kind"] != "extra"] + fixes + [l for l in lines if l["kind"] == "extra"]
'''),
    ('{"all": ("fee", "usage", "minimum", "extra"), "fees": ("fee",), "usage": ("usage", "minimum")}', '{"all": ("fee", "usage", "minimum", "correction", "extra"), "fees": ("fee",), "usage": ("usage", "minimum", "correction")}'),
    ('("credit", "revenue-usage", s(("usage", "minimum")))', '("credit", "revenue-usage", s(("usage", "minimum", "correction")))'),
    ('''"minimum": (2, f"minimum {l['plan']}"),''', '''"minimum": (2, f"minimum {l['plan']}"), "correction": (2.5, f"correction {l['plan']}"),'''),
    ('"minimum": "usage", "extra": "extra"}', '"minimum": "usage", "correction": "usage", "extra": "extra"}'),
]

FAULTS = [
    ("known on the first of the next month is in time", 'r["known"] < known and', 'r["known"] <= known and'),
    ("late usage is on the invoice of its own month", 'if r["known"] < known and r["meter"]', 'if r["meter"]'),
    ("a fall in cost lowers what was billed", "                if now > was:\n", "                if now < was:\n                    billed[m][pl] = now\n                if now > was:\n"),
    ("only the month before is corrected", "for m in sorted(m for m in billed if ", "for m in sorted(m for m in list(billed)[-1:] if "),
    ("earlier corrections are forgotten", "                    billed[m][pl] = now\n", ""),
    ("the minimum is left out of the cost", 'if l["kind"] in ("usage", "minimum"):', 'if l["kind"] == "usage":'),
    ("corrections come last", '[l for l in lines if l["kind"] != "extra"] + fixes + [l for l in lines if l["kind"] == "extra"]', "lines + fixes"),
    ("usage coupons leave it out", '"usage": ("usage", "minimum", "correction")}', '"usage": ("usage", "minimum")}'),
    ("known is not compared for a repeat", 'r["qty"], r["known"])', 'r["qty"])'),
    ("known may be before on", 'or (name == "known" and v < out["on"])', ""),
    ("known on the same day as on is bad", 'v < out["on"]', 'v <= out["on"]'),
    ("the journal has no home for it", 's(("usage", "minimum", "correction"))', 's(("usage", "minimum")) + 0 * s(("correction",))'),
    ("the correction rows come before the minimum rows", '"correction": (2.5,', '"correction": (1.5,'),
    ("only months with a new record dated in the month before the invoice's", "        billed[p] = cost(p, p)\n", "        billed[p] = cost(p, p)\n        if not lines:\n            fixes = []\n"),
    ("correction lines go by plan first", "        billed[p] = cost(p, p)\n", "        billed[p] = cost(p, p)\n        fixes.sort(key=lambda l: l['plan'])\n"),
]
