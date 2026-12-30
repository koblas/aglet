KIND = "add a case to a sum type"

EDITS = [
    ('    "package": [("size"', '    "capped": [("rate", t_rate, REQ), ("cap", t_money, REQ), ("included", count0, OPT)],\n    "package": [("size"'),
    ('    if m == "package":\n', """    if m == "capped":
        amt = rnd(q * ch["rate"], 10000)
        steps = [f"capped {q} x {rate_text(ch['rate'])} = {money(amt)}"]
        if amt > ch["cap"]:
            return ch["cap"], steps + [f"cap {money(ch['cap'])}"]
        return amt, steps
    if m == "package":
"""),
]

FAULTS = [
    ("an amount of exactly the cap counts as cut", 'if amt > ch["cap"]:', 'if amt >= ch["cap"]:'),
    ("the first step shows the amount after the cap", '= {money(amt)}"]\n        if amt > ch["cap"]', '= {money(min(amt, ch[\'cap\']))}"]\n        if amt > ch["cap"]'),
    ("a cap is optional", '("cap", t_money, REQ), ("included"', '("cap", t_money, OPT), ("included"'),
    ("the cap is read as a rate", '("cap", t_money, REQ), ("included"', '("cap", t_rate, REQ), ("included"'),
    ("there is no allowance", '            bill = max(0, q - allow)\n', '            bill = max(0, q - allow) if ch["model"] != "capped" else q\n'),
    ("the cap goes by the days of the part", '            amt, psteps = price(ch, bill)\n', '            amt, psteps = price(dict(ch, cap=rnd(ch["cap"] * d, Dd)) if "cap" in ch else ch, bill)\n'),
    ("the line costs the amount before the cap", 'return ch["cap"], steps +', 'return amt, steps +'),
    ("the amount is cut down, not rounded", 'amt = rnd(q * ch["rate"], 10000)\n        steps', 'amt = q * ch["rate"] // 10000\n        steps'),
    ("the cap is compared before rounding", 'if amt > ch["cap"]:', 'if q * ch["rate"] > ch["cap"] * 10000:'),
]
