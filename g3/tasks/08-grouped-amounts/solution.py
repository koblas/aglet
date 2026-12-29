KIND = "change a public signature"

EDITS = [
    ('    return f"{s}{c // 100}.{c % 100:02d}"', '    return f"{s}{c // 100:,}.{c % 100:02d}" if GROUP[0] else f"{s}{c // 100}.{c % 100:02d}"'),
    ("def money(c):", "GROUP = [False]\n\ndef money(c):"),
    ('if o not in ("--jobs", "--format", "--verbose"):', 'if o not in ("--jobs", "--format", "--group", "--verbose"):'),
    ('    return cmd, args[1:], fmt or "text"', '    GROUP[0] = fmt in (None, "text") and any(o == "--group" for o, _ in opts)\n    return cmd, args[1:], fmt or "text"'),
]

FAULTS = [
    ("csv and json are grouped too", 'fmt in (None, "text") and any', 'any'),
    ("groups only once", 'f"{s}{c // 100:,}.{c % 100:02d}" if', 'f"{s}{c // 100000}," * (c >= 100000) + f"{c // 100 % 1000:03d}.{c % 100:02d}" if c >= 100000 and'),
    ("groups from 10,000 on", "if GROUP[0] else", "if GROUP[0] and c >= 1000000 else"),
    ("minus amounts are not grouped", 'return "-" + money(c)', 'return "-" + money(c).replace(",", "")'),
    ("the steps of explain are not grouped", 'out += ["   " + s for s in l["steps"]]', 'out += ["   " + s.replace(",", "") for s in l["steps"]]'),
    ("the journal is not grouped", '[f"  {side} {book} {money(a)}"', '[f"  {side} {book} {money(a)}".replace(",", "")'),
    ("the letter's paragraph is not grouped", '            nd = "1 day"', '            grouped, tot = tot, tot.replace(",", "")\n            nd = "1 day"'),
    ("the option takes a value", 'if a in ("--jobs", "--format"):', 'if a in ("--jobs", "--format", "--group"):'),
    ("quantities are grouped", "N(x[\"rec\"]), N(x[\"q\"])", "N(x[\"rec\"]), N(f\"{x['q']:,}\")"),
]
