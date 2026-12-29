KIND = "add a field"

EDITS = [
    ('("above", count0, REQ)],', '("above", count0, REQ), ("tag", t_id, OPT)],'),
    ('("qty", count0, REQ)]}', '("qty", count0, REQ), ("tag", t_id, OPT)]}'),
    ('vals = (r["account"], r["meter"], r["on"], r["qty"])', 'vals = (r["account"], r["meter"], r["on"], r["qty"], r.get("tag"))'),
    ('steps = [f"{r[\'id\']} {r[\'on\']} {r[\'qty\']}" for r in recs]', 'steps = [f"{r[\'id\']} {r[\'on\']} {r[\'qty\']}" + (f" {r[\'tag\']}" if "tag" in r else "") for r in recs]'),
    ('and r["meter"] == al["meter"]),', 'and r["meter"] == al["meter"]\n                               and ("tag" not in al or r.get("tag") == al["tag"])),'),
    ('T(al["meter"]), N(al["above"])', 'T(al["meter"]), T(al["tag"]) if "tag" in al else None, N(al["above"])'),
    ('["alert", "account", "meter", "above", "reached", "quantity"]', '["alert", "account", "meter", "tag", "above", "reached", "quantity"]'),
    ('[False, False, False, True, False, True])', '[False, False, False, False, True, False, True])'),
]

FAULTS = [
    ("a repeat may change its tag", 'r["qty"], r.get("tag"))', 'r["qty"])'),
    ("a repeat may lose its tag", 'if first_use[r["id"]] != vals:', 'if first_use[r["id"]] != vals and (first_use[r["id"]][:4] != vals[:4] or vals[4]):'),
    ("an alert's tag is not looked at", 'and ("tag" not in al or r.get("tag") == al["tag"])', ''),
    ("an alert without a tag watches untagged records only", '("tag" not in al or r.get("tag") == al["tag"])', 'r.get("tag") == al.get("tag")'),
    ("an alert with a tag also counts untagged records", 'r.get("tag") == al["tag"])', 'r.get("tag", al["tag"]) == al["tag"])'),
    ("explain leaves the tag out", '(f" {r[\'tag\']}" if "tag" in r else "")', '""'),
    ("the column stands after above", 'T(al["tag"]) if "tag" in al else None, N(al["above"])', 'N(al["above"]), T(al["tag"]) if "tag" in al else None'),
]
