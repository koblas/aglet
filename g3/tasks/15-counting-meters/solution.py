KIND = "add a case to a sum type"

EDITS = [
    ('t_enum("sum", "max", "last")', 't_enum("sum", "max", "last", "count", "days")'),
    ('                q = max(r["qty"] for r in recs)\n', '                q = max(r["qty"] for r in recs)\n            elif agg == "count":\n                q = len(recs)\n            elif agg == "days":\n                q = len({r["on"] for r in recs})\n'),
]

FAULTS = [
    ("records of 0 are not counted", "q = len(recs)", 'q = sum(1 for r in recs if r["qty"])'),
    ("days with nothing but 0 are not counted", 'q = len({r["on"] for r in recs})', 'q = len({r["on"] for r in recs if r["qty"]})'),
    ("days counts the span from first to last", 'q = len({r["on"] for r in recs})', 'q = (recs[-1]["on"] - recs[0]["on"]).days + 1'),
    ("days counts records", 'q = len({r["on"] for r in recs})', 'q = len(recs)'),
    ("days counts days of the month whatever the part", 'q = len({r["on"] for r in recs})', 'q = len({r["on"] for r in D.usage.get(a, []) if r["meter"] == ch["meter"] and pof(r["on"]) == p})'),
    ("alerts count records too", '                    s += r["qty"]\n', '                    s += r["qty"] if D.meters[r["meter"]]["agg"] != "count" else 1\n'),
    ("a record on a trial day is counted", 'and not (s["ts"] <= r["on"] < s["te"])]', 'and (not (s["ts"] <= r["on"] < s["te"]) or D.meters[ch["meter"]]["agg"] == "count")]'),
]
