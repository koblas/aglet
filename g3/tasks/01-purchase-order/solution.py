KIND = "add a field"

EDITS = [
    ('("exempt", t_flag, OPT), ("terms", t_count(0, 365), OPT)]', '("exempt", t_flag, OPT), ("terms", t_count(0, 365), OPT), ("po", t_text, OPT)]'),
    ('            r.setdefault("terms", 30)\n', '            r.setdefault("terms", 30)\n            r.setdefault("po", None)\n'),
    ('f"payable  {inv[\'payable\']}", ""]', 'f"payable  {inv[\'payable\']}"]\n    out += [f"order    {acc[\'po\']}".rstrip(" ")] if acc["po"] is not None else []\n    out += [""]'),
    ('TEXTF = ("account", "name", "region", "plan")', 'TEXTF = ("account", "name", "region", "po", "plan")'),
    ('if f in ("account", "name", "region"):', 'if f in ("account", "name", "region", "po"):'),
    ('a = acc["id"] if f == "account" else acc[f]', 'a = acc["id"] if f == "account" else acc[f] or ""'),
    ('T(D.accounts[i["account"]]["region"]), N(len(i["lines"])),', 'T(D.accounts[i["account"]]["region"]),\n                 T(D.accounts[i["account"]]["po"]) if D.accounts[i["account"]]["po"] is not None else None, N(len(i["lines"])),'),
    ('total = [T("total"), None, None, N(sum(len(i["lines"])', 'total = [T("total"), None, None, None, N(sum(len(i["lines"])'),
    ('["number", "account", "region", "lines", "subtotal", "total", "due"]', '["number", "account", "region", "po", "lines", "subtotal", "total", "due"]'),
    ('[False, False, False, True, True, True, True], total)', '[False, False, False, False, True, True, True, True], total)'),
]

FAULTS = [
    ("the order line stands before payable", """f"payable  {inv['payable']}"]\n    out += [f"order    {acc['po']}".rstrip(" ")] if acc["po"] is not None else []\n""", """*([f"order    {acc['po']}"] if acc["po"] is not None else []), f"payable  {inv['payable']}"]\n"""),
    ("an account without an order shows an empty line", """.rstrip(" ")] if acc["po"] is not None else []""", """.rstrip(" ")] if acc["po"] is not None else ["order    -"]"""),
    ("a filter never matches an account without an order", """a = acc["id"] if f == "account" else acc[f] or ""\n""", """a = acc["id"] if f == "account" else acc[f]\n        if a is None:\n            return False\n"""),
    ("a filter on po knows no ~", """    _, f, op, v = node\n""", """    _, f, op, v = node\n    if f == "po" and op == "~":\n        op = "="\n"""),
    ("the column is aligned as a number", "[False, False, False, False, True, True, True, True], total)", "[False, False, False, True, True, True, True, True], total)"),
    ("an order is read as an id", '("po", t_text, OPT)', '("po", t_id, OPT)'),
    ("the empty cell of find is an empty text", """["po"]) if D.accounts[i["account"]]["po"] is not None else None""", """["po"] or "")"""),
    ("!= with a text leaves out accounts without an order", """    _, f, op, v = node\n""", """    _, f, op, v = node\n    if f == "po" and op == "!=" and v and not D.accounts[inv["account"]]["po"]:\n        return False\n"""),
]
