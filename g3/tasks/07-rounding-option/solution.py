KIND = "change a public signature"

EDITS = [
    ("def rnd(n, d):\n    return (2 * n + d) // (2 * d)", "ROUNDING = ['up']\n\ndef rnd(n, d):\n    down, rest = divmod(n, d)\n    up = 2 * rest > d or 2 * rest == d and (ROUNDING[0] == 'up' or down % 2 == 1)\n    return down + up"),
    ('if a in ("--jobs", "--format"):', 'if a in ("--jobs", "--format", "--rounding"):'),
    ('if o not in ("--jobs", "--format", "--verbose"):', 'if o not in ("--jobs", "--format", "--rounding", "--verbose"):'),
    ('            fmt = v\n', '            fmt = v\n    for o, v in opts:\n        if o == "--rounding":\n            if v not in ("up", "even"):\n                raise Fail("--rounding needs up or even")\n            ROUNDING[0] = v\n'),
]

FAULTS = [
    ("even means halves down", "or down % 2 == 1)", ")"),
    ("even rounds a half to the odd cent", "down % 2 == 1", "down % 2 == 0"),
    ("fees still round up", 'amt = rnd(plan["fee"] * s["seats"] * c, Dd)', 'amt = (2 * plan["fee"] * s["seats"] * c + Dd) // (2 * Dd)'),
    ("graduated prices still round up", "amt = rnd(total, 10000)", "amt = (total + 5000) // 10000"),
    ("minimums still round up", 'm = rnd(plan["minimum"] * c, Dd)', 'm = (2 * plan["minimum"] * c + Dd) // (2 * Dd)'),
    ("coupons still round up", 'rnd(base * cp["value"], 10000)', '(base * cp["value"] + 5000) // 10000'),
    ("tax still rounds up", 'tax = rnd(taxable * tx["rate"], 10000)', 'tax = (taxable * tx["rate"] + 5000) // 10000'),
    ("flat prices still round up", "amt = rnd(q * ch[\"rate\"], 10000)", "amt = (q * ch['rate'] + 5000) // 10000"),
    ("volume prices still round up", "amt = rnd(q * r, 10000)", "amt = (q * r + 5000) // 10000"),
    ("the first of two values counts", "            ROUNDING[0] = v\n", "            ROUNDING[0] = v\n            break\n"),
]
