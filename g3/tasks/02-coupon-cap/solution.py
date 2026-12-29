KIND = "add a field"

EDITS = [
    ('("months", t_count(1, 120), OPT)]', '("months", t_count(1, 120), OPT), ("cap", lambda v: t_money(v) or None, OPT)]'),
    ('            r.setdefault("months", None)\n', '            r.setdefault("months", None)\n            r.setdefault("cap", None)\n'),
    ('                if amt > 0:\n                    discs.append((cp["id"], amt))', '                cut = cp["cap"] is not None and amt > cp["cap"]\n                amt = cp["cap"] if cut else amt\n                if amt > 0:\n                    discs.append((cp["id"] + ", capped" if cut else cp["id"], amt))'),
]

FAULTS = [
    ("a discount of exactly the cap counts as cut", 'amt > cp["cap"]', 'amt >= cp["cap"]'),
    ("the cap goes on the base, not on the discount", '                amt = cp["cap"] if cut else amt\n', '                amt = rnd(min(base, cp["cap"]) * cp["value"], 10000) if cp["kind"] == "percent" else min(cp["value"], cp["cap"], base)\n'),
    ("only percent coupons are capped", 'cut = cp["cap"] is not None', 'cut = cp["kind"] == "percent" and cp["cap"] is not None'),
    ("what the cap keeps back is lost to later coupons", '                amt = cp["cap"] if cut else amt\n', '                left -= amt - cp["cap"] if cut else 0\n                amt = cp["cap"] if cut else amt\n'),
    ("the row does not say capped", '+ ", capped" if cut else cp["id"]', 'if cut else cp["id"]'),
    ("a cap of 0.00 is allowed", 't_money(v) or None', 't_money(v)'),
    ("the cap holds for the coupon's whole life", 'cut = cp["cap"] is not None', 'cut = cp["cap"] is not None and p == rp'),
]
