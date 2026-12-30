KIND = "add a case to a sum type"

EDITS = [
    ('    "payment": EV + [("amount", t_money, REQ)],\n', '    "payment": EV + [("amount", t_money, REQ)],\n    "refund": EV + [("amount", t_money, REQ), ("note", t_text, OPT)],\n'),
    ('if e["kind"] == "payment" and e["on"] <= S)\n', 'if e["kind"] == "payment" and e["on"] <= S)\n    paid = max(0, paid - sum(e["amount"] for e in D.events.get(a, []) if e["kind"] == "refund" and e["on"] <= S))\n'),
    ('            elif k == "credit":\n                det', '            elif k in ("credit", "refund"):\n                det'),
    ('                if k in ("credit", "extra"):', '                if k == "refund":\n                    amt = N(money(e["amount"]))\n                    bal += e["amount"]\n                elif k in ("credit", "extra"):'),
]

FAULTS = [
    ("refunds after the standing count", 'if e["kind"] == "refund" and e["on"] <= S))', 'if e["kind"] == "refund"))'),
    ("a refund on the day of the standing does not count", 'if e["kind"] == "refund" and e["on"] <= S))', 'if e["kind"] == "refund" and e["on"] < S))'),
    ("the money can fall below 0", "paid = max(0, paid - ", "paid = (paid - "),
    ("a standing knows no refunds", "paid = max(0, paid - ", "paid = max(0, paid - 0 * "),
    ("the balance stays", '                    bal += e["amount"]\n', ''),
    ("the balance falls", 'bal += e["amount"]', 'bal -= e["amount"]'),
    ("the note is left out", 'elif k in ("credit", "refund"):', 'elif k == "credit":'),
    ("the amount has a sign", '                    amt = N(money(e["amount"]))\n                    bal', '                    amt = N("+" + money(e["amount"]))\n                    bal'),
]
