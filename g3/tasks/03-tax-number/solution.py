KIND = "add a field"

EDITS = [
    ('("rate", t_percent, REQ)],', '("rate", t_percent, REQ), ("number", t_text, OPT)],'),
    ('f"payable  {inv[\'payable\']}", ""]', 'f"payable  {inv[\'payable\']}"]\n    out += [f"tax no   {tax_number(inv)}".rstrip(" ")] if tax_number(inv) else []\n    out += [""]'),
    ('def render_explain(inv):', 'def tax_number(inv):\n    return inv["taxrow"].get("number") if inv["tax"] is not None else None\n\ndef render_explain(inv):'),
    ('return [f"{inv[\'number\']} {inv[\'account\']}"] +', 'head = f" tax {tax_number(inv)}" if tax_number(inv) else ""\n    return [f"{inv[\'number\']} {inv[\'account\']}{head}".rstrip(" ")] +'),
    ('T(pct(tx["rate"])) if tx else None,\n', 'T(pct(tx["rate"])) if tx else None,\n                             T(tx["number"]) if tx and "number" in tx else None,\n'),
    ('total = [T("total"), None, None] + [N(money(sum(x[f]', 'total = [T("total"), None, None, None] + [N(money(sum(x[f]'),
    ('["region", "name", "rate", "taxable", "exempt", "tax"]', '["region", "name", "rate", "number", "taxable", "exempt", "tax"]'),
    ('[False, False, True, True, True, True], total)', '[False, False, True, False, True, True, True], total)'),
]

FAULTS = [
    ("an exempt account's invoice shows the number", 'return inv["taxrow"].get("number") if inv["tax"] is not None else None', 'return (inv["taxrow"] or {}).get("number")'),
    ("no number when the tax comes to 0", 'if inv["tax"] is not None else None\n\ndef render_explain', 'if inv["tax"] else None\n\ndef render_explain'),
    ("the report's column stands after name", 'T(tx["name"]) if tx else None, T(pct(tx["rate"])) if tx else None,\n                             T(tx["number"]) if tx and "number" in tx else None,', 'T(tx["name"]) if tx else None, T(tx["number"]) if tx and "number" in tx else None,\n                             T(pct(tx["rate"])) if tx else None,'),
    ("the column is aligned as a number", '[False, False, True, False, True, True, True], total)', '[False, False, True, True, True, True, True], total)'),
    ("the journal does not show it", 'if tax_number(inv) else ""', 'if False else ""'),
    ("the number is required", '("number", t_text, OPT)', '("number", t_text, REQ)'),
    ("the report leaves it out when every account is exempt", 'if tx and "number" in tx else None', 'if tx and "number" in tx and x["taxable"] else None'),
]
