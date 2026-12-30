KIND = "several linked changes"

EDITS = [
    ('("terms", t_count(0, 365), OPT)],', '("terms", t_count(0, 365), OPT), ("payer", t_id, OPT)],'),
    ('        if kind == "use" and not hit:\n            pass\n', '''        if kind == "account" and "payer" in r:
            if r["payer"] not in defined["account"]:
                problems.append((rel, n, f'no such payer: {r["payer"]}'))
            elif r["payer"] == r["id"] or r["payer"] in {x["id"] for _, _, k, x in acc if k == "account" and "payer" in x}:
                problems.append((rel, n, f'bad payer: "{r["payer"]}"'))
'''),
    ("def account_invoices(D, a, upto):\n    evs = D.events.get(a, [])\n", '''def group(D, a):
    """The account and its members."""
    return [a] + sorted((m for m, x in D.accounts.items() if x.get("payer") == a), key=lambda s: s.encode())

def account_invoices(D, a, upto):
    if "payer" in D.accounts[a]:
        return {}
    evs = [dict(e, owner=m) for m in group(D, a) for e in D.events.get(m, [])]
'''),
    ("    segs = segments(D, a)\n    p = pof(evs[0][\"on\"])\n", "    segs = {m: segments(D, m) for m in group(D, a)}\n    p = pof(min(e[\"on\"] for e in evs))\n"),
    ("        lines = month_lines(D, a, segs, p)\n", '''        lines = []
        for m in group(D, a):
            for l in month_lines(D, m, segs[m], p):
                lines.append(dict(l, owner=m, text=l["text"] if m == a else f"{m}: {l['text']}"))
'''),
    ('for l in lines if l["kind"] in kinds), left)', 'for l in lines if l["kind"] in kinds and e["owner"] in (a, l["owner"])), left)'),
    ('paid = sum(e["amount"] for e in D.events.get(a, []) if', 'paid = sum(e["amount"] for m in group(D, a) for e in D.events.get(m, []) if'),
    ('r["acc"].add(inv["account"])', 'r["acc"].add(l["owner"])'),
    ('total = [T("total"), N(len(invs)), N(money(tf))', 'total = [T("total"), N(len({l["owner"] for i in invs for l in i["lines"]})), N(money(tf))'),
    ('        for n, e in enumerate(D.events.get(a, [])):\n', '''        shown = list(D.events.get(a, []))
        shown += [e for m in group(D, a)[1:] for e in D.events.get(m, []) if e["kind"] in ("credit", "payment")]
        for n, e in enumerate(shown):
'''),
    ('                    bal -= e["amount"]\n', '                    bal -= 0 if "payer" in acc else e["amount"]\n'),
]

FAULTS = [
    ("an account can be its own payer", 'r["payer"] == r["id"] or r["payer"] in', 'r["payer"] != r["id"] and r["payer"] in'),
    ("payers can form a chain", 'elif r["payer"] == r["id"] or r["payer"] in {x["id"] for _, _, k, x in acc if k == "account" and "payer" in x}:', 'elif r["payer"] == r["id"]:'),
    ("months before the payer's own first event are lost", 'p = pof(min(e["on"] for e in evs))', 'p = pof(evs[0]["on"])'),
    ("a member's coupon counts on every line", ' and e["owner"] in (a, l["owner"])', ''),
    ("a payer's coupon counts on its own lines only", 'e["owner"] in (a, l["owner"])', 'e["owner"] == l["owner"]'),
    ("coupons go by date over all accounts", "    segs = {m: segments", '    evs.sort(key=lambda e: e["on"])\n    segs = {m: segments'),
    ("a member's payment pays nothing", 'for m in group(D, a) for e in D.events.get(m, []) if', 'for e in D.events.get(a, []) if'),
    ("a member's credit is lost", 'if e["kind"] == "credit" and e["on"] <= last)', 'if e["kind"] == "credit" and e["owner"] == a and e["on"] <= last)'),
    ("revenue counts the payer", 'r["acc"].add(l["owner"])', 'r["acc"].add(a if False else inv["account"])'),
    ("the revenue total counts invoices", 'N(len({l["owner"] for i in invs for l in i["lines"]}))', "N(len(invs))"),
    ("history leaves out the members' money", 'shown += [e for m in group(D, a)[1:]', 'shown += [e for m in group(D, a)[:0]'),
    ("a member's payment moves its own balance", '0 if "payer" in acc else e["amount"]', 'e["amount"]'),
    ("all extra lines stand at the end", "        if lines:\n            last", '        lines.sort(key=lambda l: l["kind"] == "extra")\n        if lines:\n            last'),
    ("a member keeps its invoices", '    if "payer" in D.accounts[a]:\n        return {}\n', ''),
]
