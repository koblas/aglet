KIND = "change a public signature"

EDITS = [
    ('                ("records", D.records), ("repeats", D.repeats)]\n', """                ("records", D.records), ("repeats", D.repeats)]
    taken = {e.get("plan") for evs in D.events.values() for e in evs}
    redeemed = {e.get("coupon") for evs in D.events.values() for e in evs}
    D.warnings = []
    for rel, n, kind, r in cat + acc:
        if kind == "plan" and r["id"] not in taken:
            D.warnings.append(f"{rel}:{n}: warning: plan never taken: {r['id']}")
        if kind == "coupon" and r["id"] not in redeemed:
            D.warnings.append(f"{rel}:{n}: warning: coupon never redeemed: {r['id']}")
        if kind == "account" and not r["exempt"] and r["region"] not in D.taxes:
            D.warnings.append(f"{rel}:{n}: warning: no tax for region {r['region']}")
"""),
    ('        out += [f"{k} {v}" for k, v in D.counts]\n', '        out += [f"{k} {v}" for k, v in D.counts] + [f"warnings {len(D.warnings)}"] + D.warnings\n'),
]

FAULTS = [
    ("a plan named only by a change counts as never taken", 'taken = {e.get("plan") for evs in D.events.values() for e in evs}', 'taken = {e.get("plan") for evs in D.events.values() for e in evs if e["kind"] == "subscribe"}'),
    ("exempt accounts are warned about", 'if kind == "account" and not r["exempt"] and', 'if kind == "account" and'),
    ("a region is warned about once only", "        if kind == \"plan\" and r", "        if any(w.endswith(f\"no tax for region {r.get('region')}\") for w in D.warnings):\n            continue\n        if kind == \"plan\" and r"),
    ("no line when there are no warnings", '[f"warnings {len(D.warnings)}"] + D.warnings', '([f"warnings {len(D.warnings)}"] if D.warnings else []) + D.warnings'),
    ("warnings go by message, not by line", "+ D.warnings\n", "+ sorted(D.warnings, key=lambda w: w.split(': ', 2)[2])\n"),
    ("a plan with a charge counts as taken", '    redeemed = {e', '    taken |= {ch["plan"] for ch in D.charges}\n    redeemed = {e'),
    ("a coupon is warned about with its kind", "coupon never redeemed: {r['id']}", "coupon never redeemed: {r['kind']} {r['id']}"),
]
