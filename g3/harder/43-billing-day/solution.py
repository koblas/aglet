KIND = "several linked changes"

EDITS = [
    ('("terms", t_count(0, 365), OPT)],', '("terms", t_count(0, 365), OPT), ("day", t_count(1, 28), OPT)],'),
    ('            r.setdefault("terms", 30)\n', '            r.setdefault("terms", 30)\n            r.setdefault("day", 1)\n'),
    ("# ---------- timeline ----------\n", '''def begins(D, a, p):
    return date(p[0], p[1], D.accounts[a]["day"])

def within(D, a, d):
    return pof(d) if d.day >= D.accounts[a]["day"] else pprev(pof(d))

# ---------- timeline ----------
'''),
    ("def month_lines(D, a, segs, p):\n    first, nxt = pfirst(p), pfirst(pnext(p))\n", "def month_lines(D, a, segs, p):\n    first, nxt = begins(D, a, p), begins(D, a, pnext(p))\n"),
    ('if e["kind"] == "extra" and pof(e["on"]) == p:', 'if e["kind"] == "extra" and within(D, a, e["on"]) == p:'),
    ('    p = pof(evs[0]["on"])\n', '    p = within(D, a, evs[0]["on"])\n'),
    ("            last = pfirst(pnext(p)) - timedelta(days=1)\n", "            last = begins(D, a, pnext(p)) - timedelta(days=1)\n"),
    ('                rp = pof(e["on"])\n', '                rp = within(D, a, e["on"])\n'),
    ("            issued = pfirst(pnext(p))\n", "            issued = begins(D, a, pnext(p))\n"),
    ("    S = pfirst(pnext(p))\n    paid", "    S = begins(D, a, pnext(p))\n    paid"),
    ('f"period   {pfirst(p)} to {pfirst(pnext(p)) - timedelta(days=1)}"', '''f"period   {begins(D, acc['id'], p)} to {inv['issued'] - timedelta(days=1)}"'''),
    ('    S = pfirst(pnext(P))\n    inP = [r for r in D.allusage if pof(r["on"]) == P]\n', '    inP = [r for r in D.allusage if within(D, r["account"], r["on"]) == P]\n'),
    ('        acc = D.accounts[a]\n        items = []\n', '        acc = D.accounts[a]\n        S = begins(D, a, pnext(P))\n        items = []\n'),
    ("            _, st, _, stage, most = standing", "            S, st, _, stage, most = standing"),
]

FAULTS = [
    ("the day itself is in the period before", 'if d.day >= D.accounts[a]["day"]', 'if d.day > D.accounts[a]["day"]'),
    ("an extra goes by the calendar month", 'within(D, a, e["on"]) == p:', 'pof(e["on"]) == p:'),
    ("the first period is lost", '    p = within(D, a, evs[0]["on"])\n', '    p = pof(evs[0]["on"])\n'),
    ("credit goes by the calendar month", "last = begins(D, a, pnext(p)) - timedelta(days=1)", "last = pfirst(pnext(p)) - timedelta(days=1)"),
    ("coupons go by the calendar month", 'rp = within(D, a, e["on"])', 'rp = pof(e["on"])'),
    ("invoices are issued on the first", "issued = begins(D, a, pnext(p))", "issued = pfirst(pnext(p))"),
    ("the standing is taken on the first", "    S = begins(D, a, pnext(p))\n    paid", "    S = pfirst(pnext(p))\n    paid"),
    ("the shown period is the calendar month", "begins(D, acc['id'], p)", "pfirst(p)"),
    ("reports and alerts go by the calendar month", 'within(D, r["account"], r["on"]) == P', 'pof(r["on"]) == P'),
    ("history ends on the first", "        S = begins(D, a, pnext(P))\n        items", "        S = pfirst(pnext(P))\n        items"),
    ("letters are dated on the first", "            S, st, _, stage, most = standing(D, a2, by[a2], P)\n", "            _, st, _, stage, most = standing(D, a2, by[a2], P)\n            S = pfirst(pnext(P))\n"),
    ("day 29 is allowed", "t_count(1, 28)", "t_count(1, 29)"),
]
