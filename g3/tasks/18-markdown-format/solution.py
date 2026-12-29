KIND = "add a case to a sum type"

EDITS = [
    ("def emit_table(fmt, header, rows, right, total=None, above=()):\n", """def table_md(header, rows, right):
    def line(cells):
        return "|" + "".join(f" {c} |" for c in cells)
    texts = [["" if c is None else c[1].replace("|", "\\\\|") for c in r] for r in rows]
    return [line(header), line("---:" if r else "---" for r in right)] + [line(r) for r in texts]

def emit_table(fmt, header, rows, right, total=None, above=()):
    if fmt == "md":
        return table_md(header, rows, right)
"""),
    ('if v not in ("text", "csv", "json"):', 'if v not in ("text", "csv", "json", "md"):'),
    ('"--format needs text, csv or json"', '"--format needs text, csv, json or md"'),
]

FAULTS = [
    ("a bar in a cell is not escaped", '.replace("|", "\\\\|")', ''),
    ("an empty cell is a dash", '"" if c is None else c[1].replace', '"-" if c is None else c[1].replace'),
    ("every column is marked the same", '"---:" if r else "---" for r in right', '"---" for r in right'),
    ("the total row is printed", "        return table_md(header, rows, right)", "        return table_md(header, rows + ([total] if total else []), right)"),
    ("history prints its line above", "        return table_md(header, rows, right)", "        return list(above) + table_md(header, rows, right)"),
    ("a change keeps its sign", 'if y - x > 0 and fmt == "text":', 'if y - x > 0 and fmt in ("text", "md"):'),
    ("the message is as before", '"--format needs text, csv, json or md"', '"--format needs text, csv or json"'),
    ("backslashes are doubled", 'c[1].replace("|",', 'c[1].replace("\\\\", "\\\\" * 2).replace("|",'),
]
