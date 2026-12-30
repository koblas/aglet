KIND = "fix a bug"

FAULTS = [
    ('the planted bug: an amount is cut to what is left of all lines', 'rnd(base * cp["value"], 10000) if cp["kind"] == "percent" else min(cp["value"], base)', 'rnd(base * cp["value"], 10000) if cp["kind"] == "percent" else min(cp["value"], left)'),
    ('an amount is not cut to what is left', 'rnd(base * cp["value"], 10000) if cp["kind"] == "percent" else min(cp["value"], base)', 'rnd(base * cp["value"], 10000) if cp["kind"] == "percent" else min(cp["value"], sum(l["amount"] for l in lines if l["kind"] in kinds))'),
    ('an amount is cut to the fees, whatever its scope', 'rnd(base * cp["value"], 10000) if cp["kind"] == "percent" else min(cp["value"], base)', 'rnd(base * cp["value"], 10000) if cp["kind"] == "percent" else min(cp["value"], left, sum(l["amount"] for l in lines if l["kind"] == "fee"))'),
    ('an amount above its scope takes nothing', 'rnd(base * cp["value"], 10000) if cp["kind"] == "percent" else min(cp["value"], base)', 'rnd(base * cp["value"], 10000) if cp["kind"] == "percent" else (cp["value"] if cp["value"] <= base else 0)'),
    ('percents use what is left of all lines', 'rnd(base * cp["value"], 10000) if cp["kind"] == "percent" else min(cp["value"], base)', 'rnd(left * cp["value"], 10000) if cp["kind"] == "percent" else min(cp["value"], base)'),
]
