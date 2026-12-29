KIND = "add a case to a sum type"

EDITS = [
    ('REPORTS = ("revenue", "usage", "tax", "aging", "alerts")', 'REPORTS = ("revenue", "usage", "tax", "aging", "alerts", "coupons")'),
    ('        elif kind == "aging":\n', """        elif kind == "coupons":
            agg = {}
            for inv in invs:
                for cid, amt in inv["discounts"]:
                    x = agg.setdefault(cid, [0, 0])
                    x[0] += 1
                    x[1] += amt
            rows = [[T(k), T(D.coupons[k]["kind"]), N(n), N(money(amt))] for k, (n, amt) in sorted(agg.items())]
            total = [T("total"), None, N(sum(1 for i in invs if i["discounts"])), N(money(sum(x[1] for x in agg.values())))]
            out += emit_table(fmt, ["coupon", "kind", "invoices", "amount"], rows, [False, False, True, True], total)
        elif kind == "aging":
"""),
]

FAULTS = [
    ("the total counts an invoice once for each coupon", 'N(sum(1 for i in invs if i["discounts"]))', 'N(sum(x[0] for x in agg.values()))'),
    ("the total counts all invoices", 'N(sum(1 for i in invs if i["discounts"]))', 'N(len(invs))'),
    ("rows go by the first invoice", "for k, (n, amt) in sorted(agg.items())]", "for k, (n, amt) in agg.items()]"),
    ("a coupon that gives nothing has a row", "            agg = {}\n            for inv in invs:\n                for cid", "            agg = {k: [0, 0] for k in D.coupons}\n            for inv in invs:\n                for cid"),
    ("amounts have a sign", "N(n), N(money(amt))]", "N(n), N(neg(amt))]"),
    ("the scope stands in the place of the kind", 'T(D.coupons[k]["kind"])', 'T(D.coupons[k]["scope"])'),
    ("earlier months count too", '            for inv in invs:\n                for cid', '            for inv in (i for q in periods if q <= P for i in periods[q]):\n                for cid'),
]
